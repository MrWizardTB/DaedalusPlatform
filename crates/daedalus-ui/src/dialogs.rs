//! Everything that opens over the window and waits for an answer.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use daedalus_platform::ext::RunConfig;
use daedalus_platform::git;
use daedalus_platform::project;
use daedalus_platform::search::{self, Hit};
use daedalus_platform::settings::SYSTEM_THEME;
use daedalus_platform::text::search::{Options, fuzzy};
use egui::{
    Align2, Color32, Event, Id, Key, Layout, Margin, Modal, Rect, RichText, ScrollArea, Sense, Slider, Stroke, Ui,
    pos2, vec2,
};

use crate::ext::Dialog;
use crate::ide::{Content, Ide, Tone};
use crate::keys::Shortcut;
use crate::widgets::{Look, button, check, field, icon_button, row, text};
use crate::{icons, shell, theme, widgets};

/// A window in the middle. `false` when the user left it.
pub fn modal(ui: &Ui, id: &str, width: f32, title: &str, add: impl FnOnce(&mut Ui)) -> bool {
    let p = theme::p();
    let frame = crate::widgets::popup_frame()
        .inner_margin(Margin::same(0))
        .corner_radius(10);
    let id = Id::unique(("dialog", id));
    // Its top stays where it first opened, so a dialog whose content grows or shrinks
    // (choosing in a list, an error line) does not jump: it only grows downwards. It
    // first opens in the middle, as before; it moves up only to stay on the screen.
    let screen = ui.ctx().content_rect();
    // Not shown in the frame before: opened anew (whichever way it was closed), so in
    // the middle again.
    let this_frame = ui.ctx().cumulative_frame_nr();
    let last: Option<u64> = ui.data(|d| d.get_temp(id.with("shown")));
    if last.is_none_or(|f| f + 1 < this_frame) {
        ui.data_mut(|d| d.remove::<f32>(id.with("first height")));
    }
    ui.data_mut(|d| d.insert_temp(id.with("shown"), this_frame));
    let first: Option<f32> = ui.data(|d| d.get_temp(id.with("first height")));
    let mut area = Modal::default_area(id);
    if let Some(first) = first {
        let now: f32 = ui.data(|d| d.get_temp(id.with("height"))).unwrap_or(first);
        let middle = ((screen.height() - first) / 2.0).round();
        let top = middle.min(screen.height() - now - 16.0).max(16.0);
        area = area.anchor(Align2::CENTER_TOP, vec2(0.0, top));
    }
    let r = Modal::new(id)
        .area(area)
        .frame(frame)
        .backdrop_color(Color32::from_black_alpha(90))
        .show(ui.ctx(), |ui| {
            let screen = ui.ctx().content_rect();
            let width = width.min(screen.width() - 32.0);
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 8.0;
            let mut keep = true;
            if !title.is_empty() {
                let (r, _) = ui.allocate_exact_size(vec2(width, 42.0), Sense::hover());
                ui.painter().text(
                    pos2(r.left() + 20.0, r.center().y + 2.0),
                    Align2::LEFT_CENTER,
                    title,
                    theme::semibold(14.5),
                    p.text,
                );
                let x = Rect::from_center_size(pos2(r.right() - 24.0, r.center().y + 2.0), vec2(26.0, 26.0));
                let c = ui
                    .interact(x, ui.scope_id().with("close"), Sense::click())
                    .on_hover_text("Close  Escape");
                if c.hovered() {
                    ui.painter().rect_filled(x, 6.0, p.hover);
                }
                icons::mono(ui.painter(), "close", x.center(), 14.0, p.dim);
                keep = !c.clicked();
            }
            egui::Frame::new()
                .inner_margin(Margin {
                    left: 20,
                    right: 20,
                    top: 4,
                    bottom: 18,
                })
                .show(ui, |ui| {
                    // Each dialog takes its lists' heights from the window, so its buttons
                    // stay on the screen (a scrolling body here would settle too short).
                    ui.set_width(width - 40.0);
                    add(ui);
                });
            keep
        });
    let height = r.response.rect.height();
    ui.data_mut(|d| {
        if first.is_none() {
            d.insert_temp(id.with("first height"), height);
        }
        d.insert_temp(id.with("height"), height);
    });
    r.inner && !r.should_close()
}

pub fn buttons(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.add_space(6.0);
    ui.with_layout(Layout::right_to_left(egui::Align::Center).with_main_wrap(false), |ui| {
        ui.set_height(30.0);
        add(ui);
    });
}

pub fn entered(ui: &Ui) -> bool {
    ui.input(|i| i.key_pressed(Key::Enter))
}

/// Gives a field the keyboard the first time it is shown.
pub fn focus_once(ui: &Ui, id: Id, first: &mut bool) {
    if !*first {
        return;
    }
    // A new window cannot take the keyboard in its first frame, so it asks
    // until it has it.
    if ui.memory(|m| m.has_focus(id)) && ui.is_enabled() && !ui.is_sizing_pass() {
        *first = false;
    } else {
        ui.memory_mut(|m| m.request_focus(id));
        ui.ctx().request_repaint();
    }
}

pub fn name_label(ui: &mut Ui, s: &str) {
    let under = ui.painter().add(egui::Shape::Noop);
    let r = ui.label(RichText::new(s).color(theme::p().dim));
    let font = ui.style().text_styles[&egui::TextStyle::Body].clone();
    widgets::mark_found(ui, under, s, r.rect.left_top(), &font);
}

pub fn error(ui: &mut Ui, s: &str) {
    if !s.is_empty() {
        ui.add(egui::Label::new(RichText::new(s).color(theme::p().red)).wrap());
    }
}

// ---- small questions --------------------------------------------------------

type Answer = Box<dyn Fn(&mut Ide, &str)>;

/// One line of text.
pub struct Ask {
    title: String,
    label: String,
    value: String,
    button: String,
    first: bool,
    then: Answer,
}

impl Ask {
    pub fn new(title: &str, label: &str, value: &str, button: &str, then: impl Fn(&mut Ide, &str) + 'static) -> Self {
        Self {
            title: title.into(),
            label: label.into(),
            value: value.into(),
            button: button.into(),
            first: true,
            then: Box::new(then),
        }
    }
}

impl Dialog for Ask {
    fn show(&mut self, ui: &mut Ui, ide: &mut Ide) -> bool {
        let mut done = false;
        let keep = modal(ui, "ask", 420.0, &self.title, |ui| {
            name_label(ui, &self.label);
            let id = Id::unique("ask field");
            if self.first {
                // The name without its ending is what one changes.
                let n = self
                    .value
                    .rfind('.')
                    .filter(|i| *i > 0)
                    .map_or(self.value.chars().count(), |i| self.value[..i].chars().count());
                let mut st = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
                let c = |i| egui::text::CCursor::new(egui::text::CharIndex(i));
                st.cursor
                    .set_char_range(Some(egui::text::CCursorRange::two(c(0), c(n))));
                egui::TextEdit::store_state(ui.ctx(), id, st);
            }
            focus_once(ui, id, &mut self.first);
            field(ui, id, &mut self.value, "", 380.0);
            let ok = !self.value.trim().is_empty();
            done = ok && entered(ui);
            buttons(ui, |ui| {
                ui.add_enabled_ui(ok, |ui| done |= button(ui, &self.button, Look::Main).clicked());
            });
        });
        if done {
            (self.then)(ide, self.value.trim());
        }
        keep && !done
    }
}

pub struct Confirm {
    pub title: String,
    pub text: String,
    pub button: String,
    pub danger: bool,
    pub then: Box<dyn Fn(&mut Ide)>,
}

impl Dialog for Confirm {
    fn show(&mut self, ui: &mut Ui, ide: &mut Ide) -> bool {
        let mut done = false;
        let mut cancel = false;
        let keep = modal(ui, "confirm", 440.0, &self.title, |ui| {
            ui.add(egui::Label::new(&self.text).wrap());
            buttons(ui, |ui| {
                done = button(ui, &self.button, if self.danger { Look::Danger } else { Look::Main }).clicked()
                    || entered(ui);
                cancel = button(ui, "Cancel", Look::Plain).clicked();
            });
        });
        if done {
            (self.then)(ide);
        }
        keep && !done && !cancel
    }
}

/// What two branches have that the other has not.
type Lists = Result<[Vec<daedalus_platform::git::Commit>; 2], String>;

pub struct Compare {
    a: String,
    b: String,
    /// Filled by the job that reads them.
    lists: std::sync::Arc<std::sync::Mutex<Option<Lists>>>,
}

impl Compare {
    pub fn new(ide: &mut Ide, a: &str, b: &str) -> Self {
        let lists = std::sync::Arc::new(std::sync::Mutex::new(None));
        if let Some(root) = ide.git.as_ref().map(|g| g.root.clone()) {
            let (x, y, put) = (a.to_string(), b.to_string(), lists.clone());
            ide.jobs.run(
                move || -> Lists {
                    let one = daedalus_platform::git::only_in(&root, &x, &y, 200)?;
                    let two = daedalus_platform::git::only_in(&root, &y, &x, 200)?;
                    Ok([one, two])
                },
                move |_, r| {
                    if let Ok(mut l) = put.lock() {
                        *l = Some(r);
                    }
                },
            );
        }
        Self {
            a: a.into(),
            b: b.into(),
            lists,
        }
    }
}

impl Dialog for Compare {
    fn show(&mut self, ui: &mut Ui, _ide: &mut Ide) -> bool {
        let p = theme::p();
        let title = format!("Compare {} with {}", self.a, self.b);
        let mut close = false;
        let lists = self.lists.lock().map(|l| l.clone()).unwrap_or(None);
        let keep = modal(ui, "compare", 560.0, &title, |ui| {
            match &lists {
                None => {
                    ui.label(RichText::new("Reading the commits…").color(p.dim));
                }
                Some(Err(e)) => error(ui, e),
                Some(Ok(lists)) => {
                    ScrollArea::vertical()
                        .max_height(380.0)
                        .min_scrolled_height(120.0)
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            for (list, (has, not)) in lists.iter().zip([(&self.a, &self.b), (&self.b, &self.a)]) {
                                ui.add_space(6.0);
                                name_label(ui, &format!("In {has}, not in {not}"));
                                ui.add_space(4.0);
                                if list.is_empty() {
                                    ui.label(RichText::new("Nothing").color(p.faint));
                                }
                                for c in list {
                                    ui.horizontal(|ui| {
                                        ui.set_min_height(24.0);
                                        ui.label(
                                            RichText::new(&c.id[..7.min(c.id.len())])
                                                .font(theme::mono(12.0))
                                                .color(p.dim),
                                        );
                                        ui.add(egui::Label::new(RichText::new(&c.summary).color(p.text)).truncate());
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            ui.label(
                                                RichText::new(format!(
                                                    "{}, {}",
                                                    c.author,
                                                    daedalus_platform::git::ago(c.time)
                                                ))
                                                .color(p.faint),
                                            );
                                        });
                                    });
                                }
                                ui.add_space(8.0);
                            }
                        });
                }
            }
            buttons(ui, |ui| {
                close = button(ui, "Close", Look::Plain).clicked() || entered(ui)
            });
        });
        keep && !close
    }
}

/// The saved versions of a file.
pub struct History {
    path: PathBuf,
    list: Vec<(std::time::SystemTime, PathBuf)>,
}

impl History {
    pub fn new(ide: &Ide, path: &Path) -> Self {
        Self {
            path: path.into(),
            list: daedalus_platform::history::versions(&ide.env.data, path),
        }
    }
}

impl Dialog for History {
    fn show(&mut self, ui: &mut Ui, ide: &mut Ide) -> bool {
        let mut chosen = None;
        let name = self.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let title = format!("Local History of {name}");
        let keep = modal(ui, "history", 460.0, &title, |ui| {
            let p = theme::p();
            if self.list.is_empty() {
                ui.label(RichText::new("No versions yet. Each save of the file is kept here.").color(p.dim));
                return;
            }
            ui.label(
                RichText::new("Compare a version with the file. In the comparison you can take it back.").color(p.dim),
            );
            ui.spacing_mut().item_spacing.y = 0.0;
            ScrollArea::vertical()
                .max_height(340.0)
                .min_scrolled_height(340.0)
                .show(ui, |ui| {
                    for (i, (at, _)) in self.list.iter().enumerate() {
                        let time = at
                            .duration_since(std::time::UNIX_EPOCH)
                            .map_or(0, |d| d.as_secs() as i64);
                        let words = daedalus_platform::git::ago(time);
                        let (r, resp) = row(ui, 30.0, false, &words);
                        icons::mono(ui.painter(), "clock", pos2(r.left() + 20.0, r.center().y), 15.0, p.dim);
                        let words = if i == 0 { format!("{words}  (newest)") } else { words };
                        ui.painter().text(
                            pos2(r.left() + 36.0, r.center().y),
                            Align2::LEFT_CENTER,
                            words,
                            theme::ui(13.0),
                            p.text,
                        );
                        if resp.clicked() {
                            chosen = Some(i);
                        }
                    }
                });
        });
        let Some((at, file)) = chosen.and_then(|i| self.list.get(i)) else {
            return keep;
        };
        let now = ide.editor_of(&self.path).map(|e| e.buffer.rope().to_string());
        if let (Ok(old), Some(now)) = (project::read_text(file), now) {
            let time = at
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64);
            let when = daedalus_platform::git::ago(time);
            ide.show_diff(
                &format!("{name} ({when})"),
                &self.path,
                &old,
                &now,
                &when,
                "Your version",
            );
            let path = self.path.clone();
            let back = std::rc::Rc::new(move |ide: &mut Ide| {
                let syntaxes = ide.syntaxes.clone();
                ide.open(&path);
                if let Some(e) = ide.editor_of(&path) {
                    e.set_text(&old, &syntaxes);
                }
            });
            ide.note_with(
                crate::ide::Tone::Info,
                &format!("{name}, {when}"),
                "Undo brings your version back again.",
                vec![("Take this version".into(), back)],
            );
        }
        false
    }
}

/// Asks once per project before anything of it may run.
pub struct Trust;

impl Dialog for Trust {
    fn show(&mut self, ui: &mut Ui, ide: &mut Ide) -> bool {
        let Some(p) = ide.project.clone() else { return false };
        let mut answer = None;
        let keep = modal(ui, "trust", 500.0, "Do you trust this project?", |ui| {
            ui.label(
                RichText::new(ide.env.short(&p.root))
                    .font(theme::mono(12.5))
                    .color(theme::p().dim),
            );
            ui.add(egui::Label::new("Running it, its scripts and code help can start programs that the project's files decide on. Trust it only if you know where it comes from.").wrap());
            ui.add(
                egui::Label::new(
                    RichText::new("In safe mode you can read and edit everything, but nothing is started.")
                        .color(theme::p().dim),
                )
                .wrap(),
            );
            buttons(ui, |ui| {
                if button(ui, "Trust Project", Look::Main).clicked() || entered(ui) {
                    answer = Some(true);
                }
                if button(ui, "Open in Safe Mode", Look::Plain).clicked() {
                    answer = Some(false);
                }
            });
        });
        if answer == Some(true) {
            ide.trust();
        }
        keep && answer.is_none()
    }
}

/// Open Project, while another is open: here, or in a window of its own.
pub struct OpenWhere {
    root: PathBuf,
    remember: bool,
}

impl OpenWhere {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            remember: false,
        }
    }
}

impl Dialog for OpenWhere {
    fn show(&mut self, ui: &mut Ui, ide: &mut Ide) -> bool {
        let mut answer = None;
        let name = self.root.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let keep = modal(ui, "open where", 460.0, "Open Project", |ui| {
            ui.add(egui::Label::new(format!("Where should {name} open?")).wrap());
            ui.label(
                RichText::new(ide.env.short(&self.root))
                    .font(theme::mono(12.5))
                    .color(theme::p().dim),
            );
            check(ui, &mut self.remember, "Remember, don't ask again");
            buttons(ui, |ui| {
                if button(ui, "New Window", Look::Main).clicked() || entered(ui) {
                    answer = Some("new");
                }
                if button(ui, "This Window", Look::Plain).clicked() {
                    answer = Some("this");
                }
            });
        });
        let Some(way) = answer else { return keep };
        if self.remember {
            ide.settings.open_project_in = way.to_string();
            ide.save_settings();
        }
        if way == "new" {
            ide.open_in_new_window(&self.root);
        } else {
            ide.open_project_here(&self.root);
        }
        false
    }
}

pub struct About;

impl Dialog for About {
    fn show(&mut self, ui: &mut Ui, ide: &mut Ide) -> bool {
        modal(ui, "about", 460.0, "About", |ui| {
            let p = theme::p();
            // The brand as the splash shows it: the tile, the drawn name, the product.
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(64.0, 64.0), Sense::hover());
                icons::draw(ui.painter(), "tile", ide.tile, r, None);
                ui.add_space(12.0);
                // Tall enough for the name, the product and the version under them.
                let (r, _) = ui.allocate_exact_size(vec2(260.0, 82.0), Sense::hover());
                crate::brand::wordmark(ui.painter(), r.min + vec2(0.0, 4.0), 18.0, p.text);
                let product = crate::brand::product_name(ui.painter(), ide.name, 26.0, p.text);
                let h = product.size().y;
                ui.painter().galley(r.min + vec2(-1.0, 26.0), product, p.text);
                ui.painter().text(
                    r.min + vec2(0.0, 30.0 + h),
                    Align2::LEFT_TOP,
                    format!("Version {}", ide.version),
                    theme::ui(12.5),
                    p.dim,
                );
            });
            ui.add_space(10.0);
            ui.add(egui::Label::new(ide.about).wrap());
            ui.add_space(4.0);
            ui.label(RichText::new(format!("Settings: {}", ide.env.short(&ide.env.config))).color(p.dim));
            ui.add_space(6.0);
            let mut credits = vec!["Fonts: Inter and JetBrains Mono (SIL Open Font License).".to_string()];
            credits.extend(
                ide.plugins
                    .iter()
                    .filter(|i| i.loaded && !i.credits.is_empty())
                    .map(|i| i.credits.to_string()),
            );
            for c in credits {
                ui.add(egui::Label::new(RichText::new(c).font(theme::ui(12.0)).color(p.dim)).wrap());
            }
            // The licences that came with the package, beside its programs.
            let licences = ide
                .env
                .bundled
                .parent()
                .map(|b| b.join("licenses"))
                .filter(|l| l.is_dir());
            if let Some(dir) = licences {
                ui.add_space(4.0);
                if ui.link("Licences of everything it brings").clicked()
                    && let Err(why) = daedalus_platform::process::open_with_system(&dir)
                {
                    ide.note(Tone::Error, "The folder was not opened", &why);
                }
            }
        })
    }
}

// ---- files ------------------------------------------------------------------

/// Asks for a name and makes it. `dir` is the folder it goes into.
pub fn new_file(ide: &mut Ide, dir: Option<PathBuf>, folder: bool) {
    let Some(root) = ide.project.as_ref().map(|p| p.root.clone()) else {
        return;
    };
    let here = ide
        .active_path()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .filter(|p| p.starts_with(&root));
    let dir = dir.or(here).unwrap_or(root.clone());
    let at = dir.strip_prefix(&root).unwrap_or(&dir).to_string_lossy().into_owned();
    let label = if at.is_empty() {
        "Name".to_string()
    } else {
        format!("Name, in {at}")
    };
    let title = if folder { "New Folder" } else { "New File" };
    ide.dialogs.push(Box::new(Ask::new(
        title,
        &label,
        "",
        "Create",
        move |ide, name| match project::create(&dir, name, folder) {
            Ok(path) => {
                ide.expanded.extend(
                    path.ancestors()
                        .skip(1)
                        .take_while(|a| a.starts_with(&root))
                        .map(Path::to_path_buf),
                );
                ide.reveal = Some(path.clone());
                if !folder {
                    // As Settings › File Encodings or .editorconfig says.
                    let (start, crlf) = crate::settings_pages::new_file_start(ide, &path);
                    if !start.is_empty() {
                        std::fs::write(&path, &start).ok();
                    }
                    ide.open(&path);
                    if crlf && let Some(e) = ide.editor_of(&path) {
                        e.buffer.set_crlf(true);
                    }
                }
                ide.files_changed();
            }
            Err(e) => ide.note(Tone::Error, "It was not created", &e),
        },
    )));
}

/// Chooses a folder.
pub struct Folder {
    title: &'static str,
    button: &'static str,
    path: String,
    at: PathBuf,
    list: Vec<project::Entry>,
    chosen: Option<PathBuf>,
    first: bool,
    /// Files with this ending are listed and chosen instead of a folder.
    files: Option<&'static str>,
    /// Files with these endings are listed and chosen as well as folders.
    also: &'static [&'static str],
    then: Answer,
}

impl Folder {
    pub fn new(
        title: &'static str,
        button: &'static str,
        from: &Path,
        then: impl Fn(&mut Ide, &str) + 'static,
    ) -> Self {
        let mut f = Self {
            title,
            button,
            path: String::new(),
            at: PathBuf::new(),
            list: Vec::new(),
            chosen: None,
            first: true,
            files: None,
            also: &[],
            then: Box::new(then),
        };
        f.go(from);
        f
    }

    /// The same, for a file whose name ends with `ending`.
    pub fn file(
        title: &'static str,
        button: &'static str,
        from: &Path,
        ending: &'static str,
        then: impl Fn(&mut Ide, &str) + 'static,
    ) -> Self {
        let mut f = Self::new(title, button, from, then);
        f.files = Some(ending);
        f.go(from);
        f
    }

    /// The same, for a folder or a file whose name ends with one of `endings`.
    pub fn folder_or_file(
        title: &'static str,
        button: &'static str,
        from: &Path,
        endings: &'static [&'static str],
        then: impl Fn(&mut Ide, &str) + 'static,
    ) -> Self {
        let mut f = Self::new(title, button, from, then);
        f.also = endings;
        f.go(from);
        f
    }

    fn ends_well(&self, name: &str) -> bool {
        let name = name.to_lowercase();
        self.files.is_some_and(|end| name.ends_with(end)) || self.also.iter().any(|end| name.ends_with(end))
    }

    fn listed(&self, dir: &Path) -> Vec<project::Entry> {
        project::list(dir)
            .into_iter()
            .filter(|e| !e.name.starts_with('.'))
            .filter(|e| e.dir || self.ends_well(&e.name))
            .collect()
    }

    fn fits(&self, path: &Path) -> bool {
        match self.files {
            None => path.is_dir() || (path.is_file() && self.ends_well(&path.to_string_lossy())),
            Some(_) => path.is_file() && self.ends_well(&path.to_string_lossy()),
        }
    }

    pub fn open(ide: &Ide) -> Self {
        let from = ide
            .memory
            .recent
            .first()
            .and_then(|p| p.parent())
            .filter(|p| p.is_dir())
            .unwrap_or(&ide.env.home);
        Self::new("Open Folder", "Open", from, |ide, p| ide.open_project(Path::new(p)))
    }

    fn go(&mut self, dir: &Path) {
        self.at = dir.to_path_buf();
        self.path = dir.to_string_lossy().into_owned();
        self.list = self.listed(dir);
        self.chosen = None;
    }
}

impl Dialog for Folder {
    fn show(&mut self, ui: &mut Ui, ide: &mut Ide) -> bool {
        let mut done = None;
        let keep = modal(ui, "folder", 620.0, self.title, |ui| {
            let id = Id::unique("folder path");
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if icon_button(ui, "chevron-up", "Folder above", false).clicked()
                    && let Some(up) = self.at.parent().map(Path::to_path_buf)
                {
                    self.go(&up);
                }
                if icon_button(ui, "resources-root", "Home", false).clicked() {
                    self.go(&ide.env.home.clone());
                }
                focus_once(ui, id, &mut self.first);
                let r = field(ui, id, &mut self.path, "Path", ui.available_width());
                if r.changed() {
                    let full = self.path.strip_prefix('~').map_or_else(
                        || PathBuf::from(&self.path),
                        |r| ide.env.home.join(r.trim_start_matches('/')),
                    );
                    if full.is_dir() {
                        self.list = self.listed(&full);
                        self.at = full;
                        self.chosen = None;
                    } else if self.fits(&full) {
                        self.chosen = Some(full);
                    }
                }
            });
            let mut into = None;
            let mut picked_now = false;
            let p = theme::p();
            egui::Frame::new()
                .fill(p.editor)
                .stroke(Stroke::new(1.0, p.line))
                .corner_radius(6)
                .inner_margin(Margin::symmetric(0, 5))
                .show(ui, |ui| {
                    ui.set_height(330.0);
                    ScrollArea::vertical()
                        .auto_shrink(false)
                        .id_salt(&self.at)
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            if self.list.is_empty() {
                                let none = if self.files.is_some() {
                                    "Nothing to choose in here"
                                } else {
                                    "No folders in here"
                                };
                                crate::widgets::empty(ui, none, "");
                            }
                            for e in &self.list {
                                let on = self.chosen.as_ref() == Some(&e.path);
                                let (r, resp) = row(ui, 27.0, on, &e.name);
                                let icon = if e.dir { "folder" } else { "file" };
                                icons::mono(ui.painter(), icon, pos2(r.left() + 24.0, r.center().y), 16.0, p.dim);
                                text(
                                    ui.painter(),
                                    pos2(r.left() + 40.0, r.center().y),
                                    Align2::LEFT_CENTER,
                                    &e.name,
                                    theme::ui(13.0),
                                    p.text,
                                    r.width() - 60.0,
                                );
                                if resp.double_clicked() && e.dir {
                                    into = Some(e.path.clone());
                                } else if resp.double_clicked() {
                                    self.chosen = Some(e.path.clone());
                                    picked_now = true;
                                } else if resp.clicked() {
                                    self.chosen = Some(e.path.clone());
                                }
                            }
                        });
                });
            if let Some(d) = into {
                self.go(&d);
            }
            let pick = self.chosen.clone().unwrap_or(self.at.clone());
            let fits = self.fits(&pick);
            if picked_now && fits {
                done = Some(pick.clone());
            }
            buttons(ui, |ui| {
                ui.add_enabled_ui(fits, |ui| {
                    if button(ui, self.button, Look::Main).clicked() || entered(ui) {
                        done = Some(pick.clone());
                    }
                });
                let w = ui.available_width();
                let (r, _) = ui.allocate_exact_size(vec2(w, 28.0), Sense::hover());
                text(
                    ui.painter(),
                    r.left_center(),
                    Align2::LEFT_CENTER,
                    &ide.env.short(&pick),
                    theme::ui(12.0),
                    p.dim,
                    w - 12.0,
                );
            });
        });
        if let Some(d) = &done {
            (self.then)(ide, &d.to_string_lossy());
        }
        keep && done.is_none()
    }
}

/// What New Project makes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Start {
    /// A folder and nothing else.
    Empty,
    /// One of the registry's templates, by index.
    Template(usize),
    /// One of the generators, by index: it runs in the Terminal.
    Generator(usize),
}

pub struct NewProject {
    name: String,
    pub(crate) place: String,
    start: Start,
    /// The package manager that runs a generator, or installs a starter's packages.
    manager: &'static str,
    /// For a framework the IDE can set up: run its generator (the default) or let
    /// Daedalus write the project.
    by_generator: bool,
    /// What runs in the Terminal, in the new folder, one command a line: the
    /// generator's (or the install), and the user's own before and after it.
    commands: String,
    /// The generator's line as it is in `commands`, to follow the name and manager.
    line: String,
    /// What `commands` was made for (see [`NewProject::key`]).
    commands_for: String,
    git: bool,
    first: bool,
    error: String,
    /// For a template: one sentence about the project, and who makes it.
    description: String,
    author: String,
}

/// May a package be called this? Generators name the project after its folder.
fn package_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 214
        && !name.starts_with(['.', '_', '-'])
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_.".contains(c))
}

impl NewProject {
    pub fn new(ide: &Ide) -> Self {
        let recent = ide
            .memory
            .recent
            .first()
            .and_then(|p| p.parent())
            .filter(|p| p.is_dir() && *p != ide.env.home);
        let place = recent.map_or_else(|| ide.env.home.join("Projects"), Path::to_path_buf);
        let mut name = "my-project".to_string();
        let mut n = 2;
        while place.join(&name).exists() {
            name = format!("my-project-{n}");
            n += 1;
        }
        let manager = ide
            .registry
            .package_managers
            .iter()
            // The one chosen in Settings, if it is installed; else the first installed.
            .find(|m| m.id == ide.settings.package_manager && ide.env.find(m.id).is_some())
            .or_else(|| {
                ide.registry
                    .package_managers
                    .iter()
                    .find(|m| ide.env.find(m.id).is_some())
            })
            .or(ide.registry.package_managers.first())
            .map_or("", |m| m.id);
        Self {
            name,
            place: place.to_string_lossy().into_owned(),
            start: Start::Empty,
            manager,
            by_generator: true,
            commands: String::new(),
            line: String::new(),
            commands_for: String::new(),
            git: true,
            first: true,
            error: String::new(),
            description: String::new(),
            author: daedalus_platform::git::identity(&ide.env, None).name,
        }
    }

    /// The generator's arguments, if it can run with the chosen manager.
    fn generator_line(&self, ide: &Ide) -> Option<(&'static str, Vec<String>)> {
        let Start::Generator(i) = self.start else { return None };
        let g = ide.registry.generators.get(i)?;
        Some((g.name, (g.command)(self.manager, self.name.trim())?))
    }

    /// What the project starts from, for the commands remembered with it.
    fn key(&self, ide: &Ide) -> String {
        match self.start {
            Start::Empty => "empty".into(),
            Start::Template(i) => ide.registry.templates.get(i).map_or("", |t| t.id).into(),
            Start::Generator(i) => ide.registry.generators.get(i).map_or("", |g| g.id).into(),
        }
    }

    /// The command New Project puts first: the generator's, or the install of the
    /// packages Daedalus wrote; nothing for an empty project or a template.
    fn default_line(&self, ide: &Ide) -> String {
        if self.starter(ide).is_some() {
            return format!("{} install", self.manager);
        }
        match self.generator_line(ide) {
            Some((_, args)) => format!("{} {}", self.manager, args.join(" ")),
            None => String::new(),
        }
    }

    /// Keeps `commands` in step with the choices: the generator's line follows the name
    /// and package manager; the lines the user wrote stay.
    fn sync_commands(&mut self, ide: &Ide) {
        let key = self.key(ide);
        let line = self.default_line(ide);
        if key != self.commands_for {
            // Another start: the user's lines remembered with it, around its command.
            let [before, after] = ide.memory.commands.get(&key).cloned().unwrap_or_default();
            let mut all = before;
            if !line.is_empty() {
                all.push(line.clone());
            }
            all.extend(after);
            self.commands = all.join("\n");
            self.commands_for = key;
        } else if line != self.line {
            let mut lines: Vec<String> = self.commands.lines().map(str::to_string).collect();
            match lines
                .iter()
                .position(|l| !self.line.is_empty() && l.trim() == self.line)
            {
                Some(i) if line.is_empty() => {
                    lines.remove(i);
                }
                Some(i) => lines[i] = line.clone(),
                None if !line.is_empty() => lines.insert(0, line.clone()),
                None => {}
            }
            self.commands = lines.join("\n");
        }
        self.line = line;
    }

    /// The user's own lines, before and after the generator's, to offer next time.
    fn remember_commands(&self, ide: &mut Ide) {
        let lines: Vec<String> = self
            .commands
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect();
        let at = lines.iter().position(|l| *l == self.line);
        let (before, after) = match at {
            Some(i) => (lines[..i].to_vec(), lines[i + 1..].to_vec()),
            None if self.line.is_empty() => (Vec::new(), lines),
            // The generator's own line was changed: nothing to tell apart.
            None => return,
        };
        let key = self.key(ide);
        if before.is_empty() && after.is_empty() {
            ide.memory.commands.remove(&key);
        } else {
            ide.memory.commands.insert(key, [before, after]);
        }
    }

    /// The generator, when it is the one to make the project.
    fn command(&self, ide: &Ide) -> Option<(&'static str, Vec<String>)> {
        self.starter(ide).is_none().then(|| self.generator_line(ide)).flatten()
    }

    /// The IDE's own setup of the framework, when it is the one to make the project.
    fn starter(&self, ide: &Ide) -> Option<daedalus_platform::ext::Starter> {
        let Start::Generator(i) = self.start else { return None };
        ide.registry.generators.get(i)?.starter.filter(|_| !self.by_generator)
    }

    fn make(&self, ide: &mut Ide) -> Result<(), String> {
        let name = self.name.trim();
        if name.is_empty() || name.contains(['/', '\\']) || name.starts_with('.') {
            return Err("Give the project a name without slashes.".into());
        }
        let generator = self.command(ide);
        let starter = self.starter(ide);
        let made = match self.start {
            Start::Generator(i) => ide.registry.generators.get(i).map(|g| g.made),
            _ => None,
        };
        if matches!(self.start, Start::Generator(_)) {
            if !package_name_ok(name) {
                return Err("The package is named after the project: use small letters, digits and - only.".into());
            }
            if generator.is_none() && starter.is_none() {
                return Err("That package manager cannot run this generator. Choose another.".into());
            }
        }
        // The package manager, when the commands still use it.
        if !self.line.is_empty()
            && self.commands.lines().any(|l| l.trim() == self.line)
            && ide.env.find(self.manager).is_none()
        {
            let get = ide.registry.package_managers.iter().find(|m| m.id == self.manager);
            return Err(format!(
                "{} is not installed. {}",
                self.manager,
                get.map_or("", |m| m.get)
            ));
        }
        let root = PathBuf::from(&self.place).join(name);
        if root.exists() && std::fs::read_dir(&root).is_ok_and(|mut d| d.next().is_some()) {
            return Err("There is already something in that folder.".into());
        }
        std::fs::create_dir_all(&root).map_err(|e| format!("{}: {e}", root.display()))?;
        let template = match self.start {
            Start::Template(i) => ide.registry.templates.get(i).cloned(),
            _ => None,
        };
        let info = daedalus_platform::ext::ProjectInfo::new(name, &self.description, &self.author);
        let files = match (&template, &starter) {
            (Some(t), _) => (t.files)(&info),
            (None, Some(s)) => (s.files)(&info, self.manager),
            _ => Vec::new(),
        };
        {
            for (path, text) in files {
                let to = root.join(path);
                if let Some(d) = to.parent() {
                    std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
                }
                project::write_file(&to, &text)?;
            }
        }
        // A generator wants the folder empty: Git comes after it, if it made a project.
        if self.git && generator.is_none() {
            let env = ide.env.clone();
            daedalus_platform::git::run(&env, &root, &["init", "-b", "main"]).ok();
        }
        // The user's own new project: nothing to be afraid of.
        let root = root.canonicalize().map_err(|e| e.to_string())?;
        ide.memory.project(&root).trusted = true;
        self.remember_commands(ide);
        // What runs once the project is open, in this window or a new one.
        let mut open = Vec::new();
        if let Some(t) = template.filter(|t| !t.open.is_empty()) {
            open.push(PathBuf::from(t.open));
        }
        if let Some(s) = starter {
            open.push(PathBuf::from(s.open));
        }
        let title = match (&generator, &starter) {
            (Some((title, _)), _) => (*title).to_string(),
            (None, Some(_)) => format!("Set up {name}"),
            _ => "Commands".to_string(),
        };
        let setup = daedalus_platform::windows::Setup {
            open,
            title,
            script: crate::run::script(&self.commands),
            git_when: made.filter(|_| self.git && generator.is_some()).unwrap_or("").into(),
        };
        setup.save(&ide.env.config, &root)?;
        ide.open_project(&root);
        Ok(())
    }

    /// The list on the left: the empty project, templates, then frameworks.
    fn list(&mut self, ui: &mut Ui, ide: &Ide) {
        let p = theme::p();
        let mut item = |ui: &mut Ui, start: Start, icon: &str, name: &str| {
            let (r, resp) = row(ui, 32.0, self.start == start, name);
            icons::color(ui.painter(), icon, pos2(r.left() + 24.0, r.center().y), 18.0, p.dim);
            ui.painter().text(
                pos2(r.left() + 42.0, r.center().y),
                Align2::LEFT_CENTER,
                name,
                theme::ui(13.0),
                p.text,
            );
            if resp.clicked() {
                self.start = start;
                self.error.clear();
            }
        };
        item(ui, Start::Empty, "folder", "Empty Project");
        for (i, t) in ide.registry.templates.iter().enumerate() {
            item(ui, Start::Template(i), t.icon, t.name);
        }
        if !ide.registry.generators.is_empty() {
            ui.add_space(10.0);
            ui.label(RichText::new("    Frameworks").color(p.faint).font(theme::ui(12.0)));
            ui.add_space(2.0);
            for (i, g) in ide.registry.generators.iter().enumerate() {
                item(ui, Start::Generator(i), g.icon, g.name);
            }
        }
    }

    /// Who makes a framework's project: Daedalus, with the framework set up, or the
    /// framework's own generator, with its questions.
    fn how(&mut self, ui: &mut Ui, ide: &Ide, s: daedalus_platform::ext::Starter) {
        let p = theme::p();
        name_label(ui, "Set up by");
        let name = match self.start {
            Start::Generator(i) => ide.registry.generators.get(i).map_or("", |g| g.name),
            _ => "",
        };
        for (by_generator, title, about) in [
            (true, format!("{name}'s generator"), s.generator.to_string()),
            (false, "Daedalus".to_string(), s.about.to_string()),
        ] {
            let on = self.by_generator == by_generator;
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
            let c = pos2(r.left() + 8.0, r.center().y);
            ui.painter()
                .circle_stroke(c, 6.0, Stroke::new(1.0, if on { p.accent } else { p.field_edge }));
            if on {
                ui.painter().circle_filled(c, 3.5, p.accent);
            }
            crate::widgets::focus_ring(ui, &resp, r.expand(1.0), theme::R_ROW);
            let gal = ui.painter().layout_no_wrap(title.clone(), theme::ui(13.0), p.text);
            let w = gal.size().x;
            ui.painter()
                .galley(pos2(r.left() + 22.0, r.center().y - gal.size().y / 2.0), gal, p.text);
            crate::widgets::text(
                ui.painter(),
                pos2(r.left() + 30.0 + w, r.center().y),
                Align2::LEFT_CENTER,
                &about,
                theme::ui(12.0),
                p.faint,
                r.width() - w - 34.0,
            );
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, &title));
            if resp.clicked() {
                self.by_generator = by_generator;
                self.error.clear();
            }
        }
    }

    /// The package managers: the ones not installed, or that cannot run this generator, say why.
    fn managers(&mut self, ui: &mut Ui, ide: &Ide) {
        let p = theme::p();
        let Start::Generator(i) = self.start else { return };
        let Some(g) = ide.registry.generators.get(i) else {
            return;
        };
        name_label(ui, "Package manager");
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for m in &ide.registry.package_managers {
                let installed = ide.env.find(m.id).is_some();
                let runs = self.starter(ide).is_some() || (g.command)(m.id, "x").is_some();
                let on = self.manager == m.id;
                let ink = if installed && runs { p.text } else { p.faint };
                let gal = ui.painter().layout_no_wrap(m.name.into(), theme::ui(13.0), ink);
                let sense = if installed && runs {
                    Sense::click()
                } else {
                    Sense::hover()
                };
                let (r, resp) = ui.allocate_exact_size(vec2(gal.size().x + 26.0, 28.0), sense);
                let edge = if on {
                    Stroke::new(1.5, p.accent)
                } else {
                    Stroke::new(1.0, p.field_edge)
                };
                let fill = if on {
                    p.selected
                } else if resp.hovered() && installed && runs {
                    p.hover
                } else {
                    Color32::TRANSPARENT
                };
                ui.painter()
                    .rect(r, theme::R_PILL, fill, edge, egui::StrokeKind::Inside);
                crate::widgets::focus_ring(ui, &resp, r.expand(3.0), theme::R_PILL);
                ui.painter().galley(r.center() - gal.size() / 2.0, gal, ink);
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, installed && runs, on, m.name));
                let resp = if !installed {
                    resp.on_hover_text(format!("{} is not installed. {}", m.name, m.get))
                } else if !runs {
                    resp.on_hover_text(format!("{} cannot run {}. Choose another.", m.name, g.name))
                } else {
                    resp
                };
                if resp.clicked() {
                    self.manager = m.id;
                    self.error.clear();
                }
            }
        });
    }
}

impl Dialog for NewProject {
    fn show(&mut self, ui: &mut Ui, ide: &mut Ide) -> bool {
        let mut done = false;
        let mut browse = false;
        // The page takes the width there is beside the list.
        let width = (ui.ctx().content_rect().width() - 32.0).min(720.0);
        let page = (width - 40.0 - 230.0 - 12.0 - 8.0).max(200.0);
        self.sync_commands(ide);
        let keep = modal(ui, "new project", width, "New Project", |ui| {
            let p = theme::p();
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(230.0);
                    ui.spacing_mut().item_spacing.y = 1.0;
                    let short = (ui.ctx().content_rect().height() - 230.0).clamp(140.0, 460.0);
                    let list = ScrollArea::vertical().id_salt("starters").max_height(short);
                    list.show(ui, |ui| self.list(ui, ide));
                });
                ui.add_space(12.0);
                ui.vertical(|ui| {
                    ui.set_width(page);
                    // As tall as the tallest choice: the window holds still while choosing.
                    ui.set_min_height((ui.ctx().content_rect().height() - 250.0).clamp(140.0, 500.0));
                    name_label(ui, "Name");
                    let id = Id::unique("project name");
                    focus_once(ui, id, &mut self.first);
                    if field(ui, id, &mut self.name, "", page).changed() {
                        self.error.clear();
                    }
                    name_label(ui, "Location");
                    ui.horizontal(|ui| {
                        field(ui, Id::unique("project place"), &mut self.place, "", page - 34.0);
                        browse = icon_button(ui, "folder-open", "Choose a folder", false).clicked();
                    });
                    let full = PathBuf::from(&self.place).join(self.name.trim());
                    ui.label(
                        RichText::new(format!("It will be created in {}", ide.env.short(&full)))
                            .color(p.faint)
                            .font(theme::ui(12.0)),
                    );
                    if let Start::Generator(i) = self.start
                        && let Some(s) = ide.registry.generators.get(i).and_then(|g| g.starter)
                    {
                        self.how(ui, ide, s);
                    }
                    if matches!(self.start, Start::Template(_)) || self.starter(ide).is_some() {
                        name_label(ui, "Description");
                        field(
                            ui,
                            Id::unique("project about"),
                            &mut self.description,
                            "One sentence about it",
                            page,
                        );
                        name_label(ui, "Author");
                        field(ui, Id::unique("project author"), &mut self.author, "Your name", page);
                    }
                    self.managers(ui, ide);
                    check(ui, &mut self.git, "Create Git repository");
                    ui.add_space(6.0);
                    let about = match self.start {
                        Start::Empty => "A folder and nothing else.",
                        Start::Template(i) => ide.registry.templates.get(i).map_or("", |t| t.description),
                        Start::Generator(i) => ide.registry.generators.get(i).map_or("", |g| g.description),
                    };
                    ui.add(egui::Label::new(RichText::new(about).color(p.dim)).wrap());
                    // The commands, as the tools' own documentation gives them: they run in
                    // the Terminal, and the user may add their own before or after.
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        name_label(ui, "Commands");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if icon_button(ui, "copy", "Copy the commands, to run them by hand", false).clicked() {
                                ui.ctx().copy_text(self.commands.clone());
                            }
                        });
                    });
                    let rows = self.commands.lines().count().clamp(2, 6);
                    let id = Id::unique("project commands");
                    let hint = "Commands of your own, one a line";
                    if crate::widgets::code_field(ui, id, &mut self.commands, hint, page, rows).changed() {
                        self.error.clear();
                    }
                    let how = if self.starter(ide).is_some() {
                        "Daedalus writes the project; then these run in the Terminal, in the new folder, one after the other, and stop at the first that fails."
                    } else if self.generator_line(ide).is_some() {
                        "They run in the Terminal, in the new folder, one after the other, and stop at the first that fails. Answer the generator's questions there."
                    } else {
                        "Run in the Terminal, in the new folder, once it is open; one after the other, stopping at the first that fails."
                    };
                    ui.add(egui::Label::new(RichText::new(how).color(p.faint).font(theme::ui(12.0))).wrap());
                    if let Start::Generator(i) = self.start
                        && let Some(g) = ide.registry.generators.get(i)
                        && crate::widgets::link(ui, &format!("About {}", g.name)).clicked()
                    {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(g.site));
                    }
                    error(ui, &self.error);
                });
            });
            // Enter makes a new line in the commands; Ctrl+Enter creates from there too.
            let in_commands = ui.memory(|m| m.has_focus(Id::unique("project commands")));
            let ctrl_enter = ui.input(|i| i.modifiers.command && i.key_pressed(Key::Enter));
            buttons(ui, |ui| {
                done = button(ui, "Create", Look::Main).clicked() || (entered(ui) && !in_commands) || ctrl_enter
            });
        });
        if browse {
            let from = PathBuf::from(&self.place);
            let from = from
                .ancestors()
                .find(|p| p.is_dir())
                .unwrap_or(&ide.env.home)
                .to_path_buf();
            // This dialog comes back with the chosen folder.
            let (name, start, manager, git) = (self.name.clone(), self.start, self.manager, self.git);
            let (by_generator, description, author) =
                (self.by_generator, self.description.clone(), self.author.clone());
            let (commands, line, commands_for) = (self.commands.clone(), self.line.clone(), self.commands_for.clone());
            ide.dialogs
                .push(Box::new(Folder::new("Location", "Choose", &from, move |ide, p| {
                    let mut n = Self::new(ide);
                    (n.name, n.place, n.start, n.manager, n.git) = (name.clone(), p.into(), start, manager, git);
                    (n.by_generator, n.description, n.author) = (by_generator, description.clone(), author.clone());
                    (n.commands, n.line, n.commands_for) = (commands.clone(), line.clone(), commands_for.clone());
                    ide.dialogs.push(Box::new(n));
                })));
            return false;
        }
        if done {
            match self.make(ide) {
                Ok(()) => return false,
                Err(e) => self.error = e,
            }
        }
        keep
    }
}

// ---- clone a repository -----------------------------------------------------

/// Clone Repository: an address, the folder it goes to, and Git's progress.
pub struct CloneRepo {
    url: String,
    /// The folder the clone goes into.
    dir: String,
    /// Where new folders go: the folder follows the address until it is edited.
    place: PathBuf,
    follows: bool,
    first: bool,
    error: String,
    running: Option<daedalus_platform::clone::Cloning>,
}

impl CloneRepo {
    pub fn new(ide: &Ide) -> Self {
        let place = PathBuf::from(NewProject::new(ide).place);
        Self {
            url: String::new(),
            dir: place.to_string_lossy().into_owned(),
            place,
            follows: true,
            first: true,
            error: String::new(),
            running: None,
        }
    }

    fn start(&mut self, ide: &Ide, ctx: &egui::Context) {
        self.error.clear();
        let ctx = ctx.clone();
        let into = PathBuf::from(self.dir.trim());
        match daedalus_platform::clone::Cloning::start(&ide.env, &self.url, &into, move || ctx.request_repaint()) {
            Ok(c) => self.running = Some(c),
            Err(e) => {
                self.error = e;
                self.first = true;
            }
        }
    }
}

impl Drop for CloneRepo {
    /// Closed while it clones: it stops, and what it wrote goes.
    fn drop(&mut self) {
        if let Some(c) = self.running.take()
            && !c.progress().done
        {
            c.cancel();
        }
    }
}

impl Dialog for CloneRepo {
    fn show(&mut self, ui: &mut Ui, ide: &mut Ide) -> bool {
        let mut go = false;
        let mut cancel = false;
        let mut browse = false;
        let progress = self.running.as_ref().map(daedalus_platform::clone::Cloning::progress);
        let busy = progress.as_ref().is_some_and(|p| !p.done);
        let width = (ui.ctx().content_rect().width() - 32.0).min(560.0);
        let inner = width - 40.0;
        let keep = modal(ui, "clone", width, "Clone Repository", |ui| {
            let p = theme::p();
            ui.add_enabled_ui(!busy, |ui| {
                name_label(ui, "URL");
                let id = Id::unique("clone url");
                focus_once(ui, id, &mut self.first);
                let hint = "https://github.com/owner/name.git";
                if field(ui, id, &mut self.url, hint, inner).changed() {
                    self.error.clear();
                    if self.follows {
                        let name = daedalus_platform::clone::name_of(&self.url);
                        self.dir = self.place.join(name).to_string_lossy().into_owned();
                    }
                }
                ui.add_space(4.0);
                name_label(ui, "Directory");
                ui.horizontal(|ui| {
                    if field(ui, Id::unique("clone dir"), &mut self.dir, "", inner - 34.0).changed() {
                        self.follows = false;
                        self.error.clear();
                    }
                    browse = icon_button(ui, "folder-open", "Choose a folder", false).clicked();
                });
            });
            ui.add_space(8.0);
            match &progress {
                Some(pr) if !pr.done => {
                    ui.label(
                        RichText::new(format!("{}…", pr.step))
                            .color(p.dim)
                            .font(theme::ui(12.5)),
                    );
                    let (r, _) = ui.allocate_exact_size(vec2(inner, 4.0), Sense::hover());
                    ui.painter().rect_filled(r, 2.0, p.line);
                    let part = pr.part.unwrap_or(0.0);
                    let fill = Rect::from_min_size(r.min, vec2(r.width() * part, r.height()));
                    ui.painter().rect_filled(fill, 2.0, p.accent);
                    ui.add_space(4.0);
                }
                _ => {
                    ui.label(
                        RichText::new("The project opens when Git is done. You can say then whether to trust it.")
                            .color(p.faint)
                            .font(theme::ui(12.0)),
                    );
                }
            }
            error(ui, &self.error);
            buttons(ui, |ui| {
                ui.add_enabled_ui(!busy && !self.url.trim().is_empty(), |ui| {
                    go = button(ui, "Clone", Look::Main).clicked() || (entered(ui) && !busy);
                });
                cancel = button(ui, "Cancel", Look::Plain).clicked();
            });
        });
        if cancel || !keep {
            return false;
        }
        // Done: open it, as any project from elsewhere, not yet trusted.
        if let Some(pr) = &progress
            && pr.done
        {
            let c = self.running.take();
            match &pr.error {
                Some(e) => {
                    self.error = e.clone();
                    // Back to the address, to put it right.
                    self.first = true;
                }
                None => {
                    drop(c);
                    let into = PathBuf::from(self.dir.trim());
                    let root = into.canonicalize().unwrap_or(into);
                    ide.open_project(&root);
                    return false;
                }
            }
        }
        if browse {
            let from = PathBuf::from(self.dir.trim());
            let from = from
                .ancestors()
                .find(|p| p.is_dir())
                .unwrap_or(&ide.env.home)
                .to_path_buf();
            let url = self.url.clone();
            ide.dialogs.push(Box::new(Folder::new(
                "Clone Into",
                "Choose",
                &from,
                move |ide, chosen| {
                    let mut c = Self::new(ide);
                    c.url.clone_from(&url);
                    c.place = PathBuf::from(chosen);
                    let name = daedalus_platform::clone::name_of(&url);
                    c.dir = c.place.join(name).to_string_lossy().into_owned();
                    c.first = false;
                    ide.dialogs.push(Box::new(c));
                },
            )));
            return false;
        }
        if go && self.url.trim().is_empty() {
            self.error = "Paste the address of the repository.".into();
        } else if go {
            let ctx = ui.ctx().clone();
            self.start(ide, &ctx);
        }
        if busy {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
        }
        true
    }
}

// ---- run configurations -----------------------------------------------------

pub struct RunConfigs {
    list: Vec<Item>,
    at: usize,
    /// What a file or folder chooser, open over this dialog, gave back.
    picked: std::rc::Rc<std::cell::RefCell<Option<(Pick, String)>>>,
    /// Problems are shown once OK, Apply or Run was tried.
    tried: bool,
}

struct Item {
    c: RunConfig,
    /// Its name when the dialog opened or was last applied, to follow a rename.
    was: Option<String>,
}

#[derive(Clone, Copy)]
enum Pick {
    Target,
    Dir,
    EnvFile,
    Option(&'static str),
}

/// What the dialog does at its end.
#[derive(Clone, Copy, PartialEq)]
enum End {
    Stay,
    Apply,
    Ok,
    Run,
    Cancel,
}

impl RunConfigs {
    pub fn new(ide: &Ide) -> Self {
        let list: Vec<Item> = ide
            .runs
            .configs
            .iter()
            .map(|c| Item {
                c: c.clone(),
                was: Some(c.name.clone()),
            })
            .collect();
        let at = list.iter().position(|i| i.c.name == ide.runs.selected).unwrap_or(0);
        Self {
            list,
            at,
            picked: std::rc::Rc::default(),
            tried: false,
        }
    }

    fn configs(&self) -> Vec<RunConfig> {
        self.list.iter().map(|i| i.c.clone()).collect()
    }

    /// The first configuration with a problem, and the problem.
    fn problem(&self) -> Option<(usize, String)> {
        let all = self.configs();
        all.iter().enumerate().find_map(|(i, c)| {
            c.problem(&all).map(|p| {
                (
                    i,
                    format!(
                        "{}: {p}",
                        if c.name.trim().is_empty() {
                            "A configuration"
                        } else {
                            c.name.trim()
                        }
                    ),
                )
            })
        })
    }

    /// A name no other configuration has.
    fn free_name(&self, base: &str) -> String {
        let mut name = base.to_string();
        let mut n = 2;
        while self.list.iter().any(|i| i.c.name == name) {
            name = format!("{base} ({n})");
            n += 1;
        }
        name
    }

    /// Saves, and tells the IDE: renames are followed in what runs, in the choice and
    /// in the configurations that run others first.
    fn apply(&mut self, ide: &mut Ide) -> bool {
        // Old names to new, all at once: two configurations that swap names stay apart.
        let renamed: std::collections::HashMap<String, String> = self
            .list
            .iter()
            .filter_map(|i| i.was.clone().filter(|w| *w != i.c.name).map(|w| (w, i.c.name.clone())))
            .collect();
        let follow = |name: &mut String| {
            if let Some(new) = renamed.get(name.as_str()) {
                name.clone_from(new);
            }
        };
        for i in &mut self.list {
            i.c.before.iter_mut().for_each(follow);
            // A variable without a name is not one.
            i.c.env.retain(|(k, _)| !k.trim().is_empty());
            for (k, _) in &mut i.c.env {
                *k = k.trim().to_string();
            }
        }
        for r in &mut ide.runs.list {
            follow(&mut r.config.name);
        }
        follow(&mut ide.runs.selected);
        // Names that are gone are taken out of the lists of those that ran them first.
        let names: Vec<String> = self.list.iter().map(|i| i.c.name.clone()).collect();
        for i in &mut self.list {
            i.c.before.retain(|b| names.contains(b));
        }
        let all = self.configs();
        if let Some(Err(e)) = ide.project.as_ref().map(|p| p.save_runs(&all)) {
            ide.note(Tone::Error, "The configurations were not saved", &e);
            return false;
        }
        ide.runs.problem = None;
        ide.runs.temporary = all.iter().filter(|c| c.temporary).cloned().collect();
        ide.runs.configs.clone_from(&all);
        if let Some(c) = all.get(self.at) {
            ide.runs.selected.clone_from(&c.name);
        }
        for i in &mut self.list {
            i.was = Some(i.c.name.clone());
        }
        ide.remember();
        ide.files_changed();
        true
    }

    fn choose(&self, ide: &mut Ide, pick: Pick, title: &'static str, folder: bool, from: &str) {
        let root = ide.project.as_ref().map(|p| p.root.clone()).unwrap_or_default();
        let start = if from.trim().is_empty() {
            root.clone()
        } else {
            let p = root.join(from.trim());
            if p.is_dir() {
                p
            } else {
                p.parent().map_or(root.clone(), Path::to_path_buf)
            }
        };
        let back = self.picked.clone();
        let then = move |_: &mut Ide, chosen: &str| {
            // Inside the project it is kept relative to it, as the fields are.
            let path = Path::new(chosen);
            let shown = path
                .strip_prefix(&root)
                .map_or_else(|_| chosen.to_string(), |r| r.to_string_lossy().into_owned());
            *back.borrow_mut() = Some((pick, shown));
        };
        let chooser = if folder {
            Folder::new(title, "Choose", &start, then)
        } else {
            Folder::file(title, "Choose", &start, "", then)
        };
        ide.dialogs.push(Box::new(chooser));
    }
}

/// A field with a list of what it is often set to, opened at its right.
fn combo_field(ui: &mut Ui, id: Id, value: &mut String, hint: &str, choices: &[String], width: f32) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        changed |= field(ui, id, value, hint, width - 34.0).changed();
        let r = icon_button(ui, "chevron-down", "Choose", false);
        widgets::menu_of(&r, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for c in choices {
                if widgets::menu_item(ui, "", c, "", true).clicked() {
                    value.clone_from(c);
                    changed = true;
                    ui.close();
                }
            }
        });
    });
    changed
}

/// A field with a button that chooses a file or folder.
fn path_field(ui: &mut Ui, id: Id, value: &mut String, hint: &str, width: f32) -> (bool, bool) {
    let mut changed = false;
    let mut browse = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        changed = field(ui, id, value, hint, width - 34.0).changed();
        browse = icon_button(ui, "folder", "Choose…", false).clicked();
    });
    (changed, browse)
}

impl Dialog for RunConfigs {
    fn show(&mut self, ui: &mut Ui, ide: &mut Ide) -> bool {
        // What a chooser gave back.
        if let Some((pick, value)) = self.picked.borrow_mut().take()
            && let Some(item) = self.list.get_mut(self.at)
        {
            let c = &mut item.c;
            match pick {
                Pick::Target => c.target = value,
                Pick::Dir => c.dir = value,
                Pick::EnvFile => c.env_file = value,
                Pick::Option(k) => {
                    c.options.insert(k.into(), value);
                }
            }
            c.found = false;
        }
        let mut end = End::Stay;
        let types = ide.registry.run_types.clone();
        let project = ide.project.clone();
        let screen = ui.ctx().content_rect();
        let width = (screen.width() - 32.0).min(940.0);
        let height = (screen.height() - 200.0).clamp(300.0, 560.0);
        let left = 270.0;
        let side = width - 40.0 - left - 18.0;
        let keep = modal(ui, "runs", width, "Run/Debug Configurations", |ui| {
            let p = theme::p();
            ui.horizontal_top(|ui| {
                // ---- the list, grouped by kind
                ui.vertical(|ui| {
                    ui.set_width(left);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        let r = icon_button(ui, "add", "Add New Configuration", false);
                        widgets::menu_of(&r, |ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            for t in &types {
                                if widgets::menu_item(ui, t.icon(), t.name(), "", true).clicked() {
                                    let name = self.free_name("Unnamed");
                                    self.list.push(Item {
                                        c: RunConfig {
                                            name,
                                            kind: t.id().into(),
                                            ..RunConfig::default()
                                        },
                                        was: None,
                                    });
                                    self.at = self.list.len() - 1;
                                    ui.close();
                                }
                            }
                        });
                        let some = self.at < self.list.len();
                        ui.add_enabled_ui(some, |ui| {
                            if icon_button(ui, "minus", "Remove Configuration", false).clicked() {
                                self.list.remove(self.at);
                                self.at = self.at.min(self.list.len().saturating_sub(1));
                            }
                            if icon_button(ui, "copy", "Copy Configuration", false).clicked() {
                                // A found one that is copied is saved too: the copy, which
                                // starts the same thing, would hide it otherwise.
                                self.list[self.at].c.found = false;
                                let mut c = self.list[self.at].c.clone();
                                c.temporary = false;
                                c.name = self.free_name(&format!("{} (copy)", c.name));
                                self.list.insert(self.at + 1, Item { c, was: None });
                                self.at += 1;
                            }
                        });
                        let temporary = self.list.get(self.at).is_some_and(|i| i.c.temporary || i.c.found);
                        ui.add_enabled_ui(temporary, |ui| {
                            if icon_button(ui, "save", "Save Configuration", false).clicked() {
                                let c = &mut self.list[self.at].c;
                                c.temporary = false;
                                c.found = false;
                            }
                        });
                        // Up and down among those of its kind.
                        let kind = self.list.get(self.at).map(|i| i.c.kind.clone()).unwrap_or_default();
                        let prev = (0..self.at).rev().find(|&i| self.list[i].c.kind == kind);
                        let next = (self.at + 1..self.list.len()).find(|&i| self.list[i].c.kind == kind);
                        ui.add_enabled_ui(some && prev.is_some(), |ui| {
                            if icon_button(ui, "chevron-up", "Move Up", false).clicked()
                                && let Some(i) = prev
                            {
                                self.list.swap(i, self.at);
                                self.at = i;
                            }
                        });
                        ui.add_enabled_ui(some && next.is_some(), |ui| {
                            if icon_button(ui, "chevron-down", "Move Down", false).clicked()
                                && let Some(i) = next
                            {
                                self.list.swap(i, self.at);
                                self.at = i;
                            }
                        });
                    });
                    ScrollArea::vertical()
                        .id_salt("run list")
                        .max_height(height)
                        .min_scrolled_height(height)
                        .auto_shrink(false)
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            let mut to = None;
                            // Kinds in the order of the plugins, then any no plugin knows.
                            let mut kinds: Vec<String> = types.iter().map(|t| t.id().to_string()).collect();
                            for i in &self.list {
                                if !kinds.contains(&i.c.kind) {
                                    kinds.push(i.c.kind.clone());
                                }
                            }
                            for kind in &kinds {
                                let t = types.iter().find(|t| t.id() == kind);
                                if !self.list.iter().any(|i| &i.c.kind == kind) {
                                    continue;
                                }
                                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
                                icons::color(ui.painter(), t.map_or("package", |t| t.icon()), pos2(r.left() + 16.0, r.center().y), 16.0, p.dim);
                                text(ui.painter(), pos2(r.left() + 32.0, r.center().y), Align2::LEFT_CENTER, t.map_or(kind.as_str(), |t| t.name()), theme::semibold(13.0), p.text, r.width() - 40.0);
                                for (i, item) in self.list.iter().enumerate().filter(|(_, i)| &i.c.kind == kind) {
                                    let c = &item.c;
                                    let (r, resp) = row(ui, 26.0, i == self.at, &c.name);
                                    let shown = if c.name.trim().is_empty() { "(no name)" } else { c.name.as_str() };
                                    let faint = c.found || c.temporary;
                                    let wrong = self.tried && c.problem(&self.list.iter().map(|i| i.c.clone()).collect::<Vec<_>>()).is_some();
                                    text(
                                        ui.painter(),
                                        pos2(r.left() + 34.0, r.center().y),
                                        Align2::LEFT_CENTER,
                                        shown,
                                        theme::ui(13.0),
                                        if wrong { p.red } else if faint { p.dim } else { p.text },
                                        r.width() - 44.0,
                                    );
                                    let resp = if c.found {
                                        resp.on_hover_text("Found in the project. It is saved once you change it.")
                                    } else if c.temporary {
                                        resp.on_hover_text("Temporary: made to run one file. Save it to keep it.")
                                    } else {
                                        resp
                                    };
                                    if resp.clicked() {
                                        to = Some(i);
                                    }
                                }
                            }
                            if let Some(i) = to {
                                self.at = i;
                            }
                        });
                });
                ui.add_space(18.0);
                // ---- the chosen configuration
                ui.vertical(|ui| {
                    ui.set_width(side);
                    let at = self.at;
                    let others: Vec<String> = self
                        .list
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| *i != at)
                        .map(|(_, i)| i.c.name.clone())
                        .collect();
                    let Some(item) = self.list.get_mut(at) else {
                        ui.set_min_height(height + 30.0);
                        crate::widgets::empty(ui, "No configurations", "Add one with +: a script of the project, a file, tests…");
                        return;
                    };
                    let c = &mut item.c;
                    let kind = types.iter().find(|t| t.id() == c.kind).cloned();
                    let before = c.clone();
                    let id = |s: &str| Id::unique(("run config", s, at));
                    let mut pick = None;
                    ScrollArea::vertical()
                        .id_salt(("run form", at))
                        .max_height(height + 30.0)
                        .min_scrolled_height(height + 30.0)
                        .auto_shrink(false)
                        .show(ui, |ui| {
                            ui.set_width(side - 12.0);
                            let w = side - 14.0;
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    name_label(ui, "Name");
                                    field(ui, id("name"), &mut c.name, "", w - 200.0);
                                });
                                ui.add_space(12.0);
                                ui.vertical(|ui| {
                                    ui.add_space(26.0);
                                    check(ui, &mut c.parallel, "Allow multiple instances")
                                        .on_hover_text("Run it again while it runs, in a new tab, instead of stopping it first.");
                                });
                            });
                            if let Some(t) = &kind {
                                name_label(ui, t.target_label());
                                let choices = project.as_ref().map(|p| t.targets(p)).unwrap_or_default();
                                if t.target_is_file() {
                                    if path_field(ui, id("target"), &mut c.target, "", w).1 {
                                        pick = Some((Pick::Target, false));
                                    }
                                } else if choices.is_empty() {
                                    field(ui, id("target"), &mut c.target, "", w);
                                } else {
                                    combo_field(ui, id("target"), &mut c.target, "", &choices, w);
                                }
                                let fields = project.as_ref().map(|p| t.fields(p)).unwrap_or_default();
                                for f in fields {
                                    let value = c.options.entry(f.key.to_string()).or_default();
                                    match &f.kind {
                                        daedalus_platform::ext::FieldKind::Check => {
                                            let mut on = value == "true";
                                            if check(ui, &mut on, f.label).changed() {
                                                *value = if on { "true".into() } else { String::new() };
                                            }
                                        }
                                        daedalus_platform::ext::FieldKind::Text => {
                                            name_label(ui, f.label);
                                            field(ui, id(f.key), value, &f.hint, w);
                                        }
                                        daedalus_platform::ext::FieldKind::Choice(list) => {
                                            name_label(ui, f.label);
                                            combo_field(ui, id(f.key), value, &f.hint, list, w);
                                        }
                                        daedalus_platform::ext::FieldKind::File => {
                                            name_label(ui, f.label);
                                            if path_field(ui, id(f.key), value, &f.hint, w).1 {
                                                pick = Some((Pick::Option(f.key), false));
                                            }
                                        }
                                    }
                                }
                                c.options.retain(|_, v| !v.is_empty());
                            } else {
                                ui.label(RichText::new(format!("No plugin knows the kind \"{}\": it cannot be changed or run here.", c.kind)).color(p.red));
                            }
                            name_label(ui, "Arguments");
                            field(ui, id("args"), &mut c.args, "", w);
                            name_label(ui, "Working folder, inside the project");
                            if path_field(ui, id("dir"), &mut c.dir, "The project folder", w).1 {
                                pick = Some((Pick::Dir, true));
                            }
                            // ---- environment
                            name_label(ui, "Environment variables");
                            let mut gone = None;
                            for (i, (k, v)) in c.env.iter_mut().enumerate() {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    field(ui, id(&format!("env name {i}")), k, "NAME", (w - 34.0) * 0.38);
                                    field(ui, id(&format!("env value {i}")), v, "value", (w - 34.0) * 0.62 - 4.0);
                                    if icon_button(ui, "close", "Remove Variable", false).clicked() {
                                        gone = Some(i);
                                    }
                                });
                            }
                            if let Some(i) = gone {
                                c.env.remove(i);
                            }
                            ui.horizontal(|ui| {
                                if button(ui, "Add Variable", Look::Plain).clicked() {
                                    c.env.push((String::new(), String::new()));
                                }
                            });
                            name_label(ui, "Variables from a file (.env)");
                            if path_field(ui, id("env file"), &mut c.env_file, "None", w).1 {
                                pick = Some((Pick::EnvFile, false));
                            }
                            // ---- before launch
                            name_label(ui, "Before launch: run these first; each has to succeed");
                            let mut gone = None;
                            for (i, b) in c.before.iter().enumerate() {
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(format!("{}.  {b}", i + 1)).color(p.text));
                                    if icon_button(ui, "close", "Remove", false).clicked() {
                                        gone = Some(i);
                                    }
                                });
                            }
                            if let Some(i) = gone {
                                c.before.remove(i);
                            }
                            let can: Vec<&String> = others.iter().filter(|o| !c.before.contains(o)).collect();
                            ui.add_enabled_ui(!can.is_empty(), |ui| {
                                let r = button(ui, "Add a Configuration…", Look::Plain);
                                widgets::menu_of(&r, |ui| {
                                    ui.spacing_mut().item_spacing.y = 0.0;
                                    for o in &can {
                                        if widgets::menu_item(ui, "", o, "", true).clicked() {
                                            c.before.push((*o).clone());
                                            ui.close();
                                        }
                                    }
                                });
                            });
                            ui.add_space(6.0);
                            if c.found {
                                ui.label(RichText::new("Found in the project. It is saved once you change it.").color(p.faint));
                            } else if c.temporary {
                                ui.label(RichText::new("Temporary: made to run one file. Save it with the button above the list to keep it.").color(p.faint));
                            }
                        });
                    if *c != before && c.found {
                        c.found = false;
                    }
                    if let Some((what, folder)) = pick {
                        let from = match what {
                            Pick::Target => c.target.clone(),
                            Pick::Dir => c.dir.clone(),
                            Pick::EnvFile => c.env_file.clone(),
                            Pick::Option(k) => c.option(k).to_string(),
                        };
                        let title = if folder { "Working Folder" } else { "Choose a File" };
                        self.choose(ide, what, title, folder, &from);
                    }
                });
            });
            let problem = self.problem();
            ui.horizontal(|ui| {
                if let Some((_, why)) = problem.as_ref().filter(|_| self.tried) {
                    ui.label(RichText::new(why).color(p.red));
                } else if let Some(why) = &ide.runs.problem {
                    ui.label(RichText::new(format!("{why}. It is not saved until that is corrected.")).color(p.red));
                }
            });
            buttons(ui, |ui| {
                if button(ui, "Apply", Look::Plain).clicked() {
                    end = End::Apply;
                }
                if button(ui, "Cancel", Look::Plain).clicked() {
                    end = End::Cancel;
                }
                if button(ui, "OK", Look::Main).clicked() || (entered(ui) && !ui.ctx().text_edit_focused()) {
                    end = End::Ok;
                }
                let can_run = self
                    .list
                    .get(self.at)
                    .is_some_and(|i| types.iter().any(|t| t.id() == i.c.kind));
                ui.add_enabled_ui(can_run, |ui| {
                    if button(ui, "Run", Look::Plain).clicked() {
                        end = End::Run;
                    }
                });
            });
        });
        match end {
            End::Stay => keep,
            End::Cancel => false,
            End::Apply | End::Ok | End::Run => {
                self.tried = true;
                if let Some((i, _)) = self.problem() {
                    self.at = i;
                    return true;
                }
                if !self.apply(ide) {
                    return true;
                }
                if end == End::Run
                    && let Some(c) = self.list.get(self.at).map(|i| i.c.clone())
                {
                    crate::run::start(ide, c, false);
                }
                end == End::Apply
            }
        }
    }
}

// ---- search -----------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    All,
    Files,
    /// The functions, classes and types of the whole project.
    Project,
    /// Those of the file in the editor.
    Symbols,
    Actions,
    Text,
    Recent,
    /// Places the caret was at before its jumps, with their code.
    Locations,
}

enum Found {
    File(PathBuf, Vec<usize>),
    Action(usize, Vec<usize>),
    /// Position, name, icon, and marked letters.
    Symbol(usize, String, &'static str, Vec<usize>),
    /// A symbol in some file of the project: its name, where, and marked letters.
    Place(String, daedalus_platform::lsp::Location, &'static str, Vec<usize>),
    Hit(Hit),
}

type Hits = Arc<Mutex<Option<(String, Vec<Hit>)>>>;
/// What the list was made from: tab, words, options, number of files, and the
/// servers' answers with the number of servers that were ready.
type Made = (Tab, String, Options, usize, (u64, usize));

pub struct Search {
    tab: Tab,
    what: String,
    options: Options,
    at: usize,
    first: bool,
    /// For which tab, text and options the list was made, and how many files and
    /// answers of the servers there were.
    made: Option<Made>,
    list: Vec<Found>,
    hits: Hits,
    stop: Arc<AtomicBool>,
    busy: bool,
    move_to: bool,
}

impl Search {
    pub fn new(tab: Tab, ide: &Ide) -> Self {
        let picked = ide
            .editor()
            .map(|e| e.buffer.slice(e.carets.primary().range()))
            .filter(|t| !t.contains('\n') && tab == Tab::Text);
        Self {
            tab: if ide.project.is_none() { Tab::Actions } else { tab },
            what: picked.unwrap_or_default(),
            options: Options::default(),
            at: 0,
            first: true,
            made: None,
            list: Vec::new(),
            hits: Arc::default(),
            stop: Arc::default(),
            busy: false,
            move_to: false,
        }
    }

    fn files(&self, ide: &Ide, max: usize) -> Vec<(i32, Found)> {
        // "name:12" finds the file; the line is used when it opens.
        let what = self.what.split(':').next().unwrap_or_default().trim();
        let root = ide.project.as_ref().map(|p| p.root.clone()).unwrap_or_default();
        let mut out: Vec<(i32, Found)> = ide
            .files
            .iter()
            .filter_map(|f| {
                let name = f.file_name()?.to_str()?;
                let (score, marks) = match fuzzy(what, name) {
                    Some((s, m)) => (s + 20, m),
                    None if what.contains('/') => (fuzzy(what, f.strip_prefix(&root).ok()?.to_str()?)?.0, Vec::new()),
                    None => return None,
                };
                Some((score - name.len() as i32 / 4, Found::File(f.clone(), marks)))
            })
            .collect();
        out.sort_by_key(|o| std::cmp::Reverse(o.0));
        out.truncate(max);
        out
    }

    fn actions(&self, ide: &Ide, max: usize) -> Vec<(i32, Found)> {
        let mut out: Vec<_> = ide
            .actions
            .iter()
            .enumerate()
            .filter(|(_, a)| (a.enabled)(ide))
            .filter_map(|(i, a)| {
                fuzzy(&self.what, a.name.trim_start_matches('-')).map(|(s, m)| (s, Found::Action(i, m)))
            })
            .collect();
        out.sort_by_key(|o| std::cmp::Reverse(o.0));
        out.truncate(max);
        out
    }

    fn symbols(&self, ide: &Ide, max: usize) -> Vec<(i32, Found)> {
        let Some(e) = ide.editor() else { return Vec::new() };
        let mut out: Vec<_> = e
            .outline
            .iter()
            .filter_map(|i| {
                fuzzy(&self.what, &i.name).map(|(s, m)| (s, Found::Symbol(i.at, i.name.clone(), i.kind.icon(), m)))
            })
            .collect();
        if !self.what.is_empty() {
            out.sort_by_key(|o| std::cmp::Reverse(o.0));
        }
        out.truncate(max);
        out
    }

    /// Symbols of the whole project, as the language servers find them.
    fn places(&self, ide: &mut Ide, max: usize) -> Vec<(i32, Found)> {
        let what = self.what.trim();
        if what.is_empty() || !crate::code::live_symbols(ide, what) {
            return Vec::new();
        }
        let mut seen = std::collections::HashSet::new();
        let here = ide.active_path();
        let mut out: Vec<_> = ide
            .live_symbols
            .1
            .iter()
            // In All, the file in the editor is already listed by its own symbols.
            .filter(|(_, l, _)| self.tab != Tab::All || Some(&l.path) != here.as_ref())
            .filter(|(name, l, _)| seen.insert((name.clone(), l.path.clone(), l.range.start.line)))
            .filter_map(|(name, l, kind)| {
                let plain = name.split("  in ").next().unwrap_or(name);
                let (score, marks) = fuzzy(what, plain)?;
                let icon = crate::code::symbol_icon(*kind);
                Some((score + 10, Found::Place(name.clone(), l.clone(), icon, marks)))
            })
            .collect();
        out.sort_by_key(|o| std::cmp::Reverse(o.0));
        out.truncate(max);
        out
    }

    fn make(&mut self, ide: &mut Ide) {
        // New answers, or a server that has just become ready, make the list again.
        let answers = if matches!(self.tab, Tab::Project | Tab::All) {
            (ide.live_symbols.2, crate::code::symbol_servers(ide).len())
        } else {
            (0, 0)
        };
        let key = (self.tab, self.what.clone(), self.options, ide.files.len(), answers);
        if self.made.as_ref() == Some(&key) {
            return;
        }
        // New answers of the servers keep the selection; new words or another tab start at the top.
        let same_words = self
            .made
            .as_ref()
            .is_some_and(|m| m.0 == key.0 && m.1 == key.1 && m.2 == key.2);
        self.made = Some(key);
        if !same_words {
            self.at = 0;
        }
        let some = !self.what.trim().is_empty();
        let mut list = match self.tab {
            Tab::Text => {
                self.look(ide);
                return;
            }
            Tab::Files => self.files(ide, 200),
            Tab::Actions => self.actions(ide, 200),
            Tab::Symbols => self.symbols(ide, 500),
            Tab::Project => self.places(ide, 300),
            Tab::Locations => ide
                .recent_places()
                .into_iter()
                .filter_map(|(path, line, col, text)| {
                    let name = path.file_name()?.to_string_lossy().into_owned();
                    let hay = format!("{name} {}", text.trim());
                    fuzzy(&self.what, &hay)?;
                    let hit = Hit {
                        path,
                        line,
                        start: col,
                        end: col,
                        text,
                    };
                    Some((0, Found::Hit(hit)))
                })
                .collect(),
            Tab::All if some => {
                let mut l = self.files(ide, 40);
                l.extend(self.symbols(ide, 20));
                l.extend(self.places(ide, 20));
                l.extend(self.actions(ide, 20));
                l.sort_by_key(|o| std::cmp::Reverse(o.0));
                l
            }
            Tab::All | Tab::Recent => {
                // The file one was in before comes first.
                let mut seen: Vec<PathBuf> = ide.recent_files();
                seen.retain(|p| Some(p) != ide.active_path().as_ref());
                seen.into_iter()
                    .filter_map(|p| {
                        let m = fuzzy(&self.what, p.file_name()?.to_str()?)?;
                        Some((0, Found::File(p, m.1)))
                    })
                    .collect()
            }
        };
        self.list = list.drain(..).map(|l| l.1).collect();
    }

    /// Text in every file, on a thread of its own.
    fn look(&mut self, ide: &Ide) {
        self.stop.store(true, Ordering::Relaxed);
        if self.what.chars().count() < 2 {
            self.list.clear();
            self.busy = false;
            return;
        }
        self.stop = Arc::default();
        self.busy = true;
        let (files, what, o, stop, to, ctx) = (
            ide.files.clone(),
            self.what.clone(),
            self.options,
            self.stop.clone(),
            self.hits.clone(),
            ide.ctx.clone(),
        );
        std::thread::spawn(move || {
            let hits = search::in_files(&files, &what, o, &stop);
            if !stop.load(Ordering::Relaxed) {
                if let Ok(mut t) = to.lock() {
                    *t = Some((what, hits));
                }
                ctx.request_repaint();
            }
        });
    }

    fn choose(&self, ide: &mut Ide) {
        match self.list.get(self.at) {
            Some(Found::File(p, _)) => {
                let mut n = self
                    .what
                    .split(':')
                    .skip(1)
                    .map(|n| n.trim().parse::<usize>().unwrap_or(1).max(1) - 1);
                match n.next() {
                    Some(l) => ide.open_at(p, l, n.next().unwrap_or(0)),
                    None => ide.open(p),
                }
            }
            Some(Found::Action(i, _)) => {
                let a = ide.actions[*i].clone();
                (a.run)(ide);
            }
            Some(Found::Symbol(at, ..)) => {
                ide.push_place();
                if let Some(e) = ide.editor_mut() {
                    e.go_to(*at);
                }
            }
            Some(Found::Place(_, l, ..)) => {
                ide.push_place();
                ide.open_location(l);
            }
            Some(Found::Hit(h)) => {
                ide.open_at(&h.path, h.line, h.start);
                if let Some(e) = ide.editor_mut() {
                    let (a, b) = (e.buffer.pos(h.line, h.start), e.buffer.pos(h.line, h.end));
                    e.carets = daedalus_platform::text::Carets::one(daedalus_platform::text::Caret::select(a, b));
                }
            }
            None => {}
        }
    }
}

impl Dialog for Search {
    fn show(&mut self, ui: &mut Ui, ide: &mut Ide) -> bool {
        let taken = self
            .hits
            .lock()
            .ok()
            .and_then(|mut h| h.take())
            .filter(|h| h.0 == self.what && self.tab == Tab::Text);
        if let Some((_, hits)) = taken {
            self.busy = false;
            self.list = hits.into_iter().map(Found::Hit).collect();
        }
        self.make(ide);
        let (mut done, mut to_window, mut escaped) = (false, false, false);
        let width = (ui.ctx().content_rect().width() - 80.0).min(760.0);
        let keep = modal(ui, "search", width, "", |ui| {
            let p = theme::p();
            // The keys come before the field sees them.
            let before = self.at;
            let (enter, escape) = crate::widgets::list_keys(ui, &mut self.at, self.list.len());
            escaped = escape;
            done = enter && !self.list.is_empty();
            self.move_to |= before != self.at;
            ui.add_space(10.0);
            let tabs: &[(Tab, &str)] = if ide.project.is_some() {
                &[
                    (Tab::All, "All"),
                    (Tab::Files, "Files"),
                    (Tab::Project, "Symbols"),
                    (Tab::Symbols, "This File"),
                    (Tab::Actions, "Actions"),
                    (Tab::Text, "Text"),
                    (Tab::Recent, "Recent"),
                    (Tab::Locations, "Locations"),
                ]
            } else {
                &[(Tab::Actions, "Actions")]
            };
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Tab)) {
                let i = tabs.iter().position(|t| t.0 == self.tab).unwrap_or(0);
                self.tab = tabs[(i + 1) % tabs.len()].0;
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for (t, name) in tabs {
                    let on = *t == self.tab;
                    // As in WebStorm: words, and a line in the product colour under the chosen one.
                    let g = ui.painter().layout_no_wrap((*name).into(), theme::ui(13.0), p.text);
                    let (r, resp) = ui.allocate_exact_size(g.size() + vec2(24.0, 18.0), Sense::click());
                    let ink = if on || resp.hovered() { p.text } else { p.dim };
                    ui.painter()
                        .galley_with_override_text_color(r.center() - g.size() / 2.0, g, ink);
                    if on {
                        let line = Rect::from_min_max(
                            pos2(r.left() + 6.0, r.bottom() - 2.0),
                            pos2(r.right() - 6.0, r.bottom()),
                        );
                        ui.painter().rect_filled(line, 1.0, p.accent);
                    }
                    if resp.clicked() {
                        self.tab = *t;
                    }
                }
            });
            let id = Id::unique("search field");
            focus_once(ui, id, &mut self.first);
            let hint = match self.tab {
                Tab::Text => "Text in every file",
                Tab::Files => "File name, or name:line",
                _ => "Type to search",
            };
            ui.add_space(-6.0);
            // The magnifier and the words on the middle line of a band of their own,
            // between two lines from edge to edge of the popup.
            let (band, _) = ui.allocate_exact_size(vec2(width - 40.0, 36.0), Sense::hover());
            let edge = Stroke::new(1.0, if p.dark { p.editor } else { p.line });
            let across = band.left() - 20.0..=band.left() - 20.0 + width;
            ui.painter().hline(across.clone(), band.top(), edge);
            ui.painter().hline(across, band.bottom(), edge);
            icons::mono(
                ui.painter(),
                "search",
                pos2(band.left() + 9.0, band.center().y),
                16.0,
                p.dim,
            );
            let font = theme::ui(14.0);
            let h = ui.fonts_mut(|f| f.row_height(&font));
            // As in WebStorm: on Text, Match Case and Words are toggles at the end of the field.
            let toggles = if self.tab == Tab::Text { 60.0 } else { 0.0 };
            if self.tab == Tab::Text {
                for (n, (on, short, tip)) in [
                    (&mut self.options.case, "Cc", "Match Case"),
                    (&mut self.options.words, "W", "Words"),
                ]
                .into_iter()
                .enumerate()
                {
                    let r = Rect::from_center_size(
                        pos2(band.right() - 44.0 + n as f32 * 30.0, band.center().y),
                        vec2(26.0, 24.0),
                    );
                    let resp = ui
                        .interact(r, ui.scope_id().with(("toggle", n)), Sense::click())
                        .on_hover_text(tip);
                    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, *on, tip));
                    if *on || resp.hovered() {
                        ui.painter()
                            .rect_filled(r, theme::R_ROW, if *on { p.pressed } else { p.hover });
                    }
                    if *on {
                        ui.painter()
                            .rect_stroke(r, theme::R_ROW, Stroke::new(1.0, p.accent), egui::StrokeKind::Inside);
                    }
                    ui.painter().text(
                        r.center(),
                        Align2::CENTER_CENTER,
                        short,
                        theme::semibold(12.0),
                        if *on { p.text } else { p.dim },
                    );
                    if resp.clicked() {
                        *on = !*on;
                    }
                }
            }
            let words = Rect::from_min_size(
                pos2(band.left() + 26.0, band.center().y - h / 2.0),
                vec2(band.width() - 30.0 - toggles, h),
            );
            ui.put(
                words,
                egui::TextEdit::singleline(&mut self.what)
                    .id(id)
                    .font(font)
                    .hint_text(RichText::new(hint).color(p.faint))
                    .desired_width(words.width())
                    .margin(egui::Margin::ZERO)
                    .frame(egui::Frame::NONE),
            );
            ui.advance_cursor_after_rect(band);
            ui.add_space(2.0);
            if !ui.memory(|m| m.has_focus(id)) {
                ui.memory_mut(|m| m.request_focus(id));
            }
            self.make(ide);
            let root = ide.project.as_ref().map(|p| p.root.clone()).unwrap_or_default();
            let tall = (ui.ctx().content_rect().height() - 220.0).clamp(140.0, 420.0);
            ScrollArea::vertical()
                .max_height(tall)
                .min_scrolled_height(tall)
                .auto_shrink(false)
                .show(ui, |ui| {
                    ui.set_min_height(tall - 10.0);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    if self.list.is_empty() {
                        let (t, h) = match self.tab {
                            _ if self.busy => ("Searching…", ""),
                            Tab::Text if self.what.chars().count() < 2 => ("Type at least two letters", ""),
                            Tab::Project if crate::code::symbol_servers(ide).is_empty() => (
                                "Open a code file to search its project's symbols",
                                "The language server starts with it",
                            ),
                            Tab::Locations if self.what.is_empty() => (
                                "Places you jump from will be listed here",
                                "Go to a definition, a usage or a line first",
                            ),
                            _ if self.what.is_empty() => {
                                ("Files you open will be listed here", "Tab goes to the next group")
                            }
                            _ => ("Nothing found", ""),
                        };
                        crate::widgets::empty(ui, t, h);
                    }
                    for i in 0..self.list.len() {
                        let on = i == self.at;
                        let (r, resp) = row(ui, 27.0, on, "result");
                        if on && std::mem::take(&mut self.move_to) {
                            resp.scroll_to_me(None);
                        }
                        if resp.clicked() {
                            self.at = i;
                            done = true;
                        }
                        if !ui.is_rect_visible(r) {
                            continue;
                        }
                        let (c, x) = (pos2(r.left() + 22.0, r.center().y), pos2(r.left() + 38.0, r.center().y));
                        let right = pos2(r.right() - 14.0, r.center().y);
                        let font = theme::ui(13.0);
                        match &self.list[i] {
                            Found::File(f, marks) => {
                                shell::file_icon(ui.painter(), ide, Some(f), c);
                                let name = f.file_name().unwrap_or_default().to_string_lossy();
                                let t =
                                    crate::widgets::marked_text(ui.painter(), x, &name, marks, &font, r.width() * 0.6);
                                let dir = f
                                    .parent()
                                    .and_then(|d| d.strip_prefix(&root).ok())
                                    .unwrap_or(Path::new(""))
                                    .to_string_lossy();
                                text(
                                    ui.painter(),
                                    t.right_center() + vec2(8.0, 0.0),
                                    Align2::LEFT_CENTER,
                                    &dir,
                                    theme::ui(13.0),
                                    p.faint,
                                    right.x - t.right() - 20.0,
                                );
                            }
                            Found::Action(a, marks) => {
                                let act = &ide.actions[*a];
                                if !act.icon.is_empty() {
                                    icons::color(ui.painter(), act.icon, c, 16.0, p.dim);
                                }
                                let t = crate::widgets::marked_text(
                                    ui.painter(),
                                    x,
                                    act.name.trim_start_matches('-'),
                                    marks,
                                    &font,
                                    r.width() * 0.6,
                                );
                                text(
                                    ui.painter(),
                                    t.right_center() + vec2(10.0, 0.0),
                                    Align2::LEFT_CENTER,
                                    act.menu,
                                    theme::ui(12.0),
                                    p.faint,
                                    160.0,
                                );
                                text(
                                    ui.painter(),
                                    right,
                                    Align2::RIGHT_CENTER,
                                    &ide.keymap.text(*a),
                                    theme::ui(12.0),
                                    p.dim,
                                    200.0,
                                );
                            }
                            Found::Symbol(_, name, icon, marks) => {
                                icons::color(ui.painter(), icon, c, 16.0, p.dim);
                                crate::widgets::marked_text(ui.painter(), x, name, marks, &font, r.width() - 60.0);
                            }
                            Found::Place(name, l, icon, marks) => {
                                icons::color(ui.painter(), icon, c, 16.0, p.dim);
                                let (plain, owner) = name.split_once("  in ").unwrap_or((name, ""));
                                let t =
                                    crate::widgets::marked_text(ui.painter(), x, plain, marks, &font, r.width() * 0.5);
                                if !owner.is_empty() {
                                    text(
                                        ui.painter(),
                                        t.right_center() + vec2(8.0, 0.0),
                                        Align2::LEFT_CENTER,
                                        owner,
                                        theme::ui(12.0),
                                        p.faint,
                                        160.0,
                                    );
                                }
                                let file = l.path.strip_prefix(&root).unwrap_or(&l.path).to_string_lossy();
                                text(
                                    ui.painter(),
                                    right,
                                    Align2::RIGHT_CENTER,
                                    &format!("{file}:{}", l.range.start.line + 1),
                                    theme::ui(12.0),
                                    p.dim,
                                    r.width() * 0.35,
                                );
                            }
                            Found::Hit(h) => {
                                let name = format!(
                                    "{}:{}",
                                    h.path.file_name().unwrap_or_default().to_string_lossy(),
                                    h.line + 1
                                );
                                let e = text(
                                    ui.painter(),
                                    right,
                                    Align2::RIGHT_CENTER,
                                    &name,
                                    theme::ui(12.0),
                                    p.dim,
                                    r.width() * 0.4,
                                );
                                hit_text(ui, h, pos2(r.left() + 16.0, r.center().y), e.left() - r.left() - 30.0);
                            }
                        }
                    }
                });
            // As in WebStorm: where the chosen file is, under the list.
            let chosen = match self.list.get(self.at) {
                Some(Found::File(f, _)) => Some(f.clone()),
                Some(Found::Place(_, l, ..)) => Some(l.path.clone()),
                _ => None,
            };
            // The line is always there, so the popup keeps its size as the choice moves.
            let under = chosen
                .filter(|_| self.tab != Tab::Text)
                .map(|f| ide.env.short(&f))
                .unwrap_or_default();
            // One row under the list, as tall in every tab: the path, or on Text the count
            // and the way to the Find window.
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), 22.0),
                Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_height(22.0);
                    if self.tab == Tab::Text && !self.list.is_empty() {
                        let n = self.list.len();
                        ui.label(
                            RichText::new(format!("{n}{} places", if n >= 2000 { "+" } else { "" }))
                                .color(p.dim)
                                .size(12.0),
                        );
                        ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                            to_window = crate::widgets::link(ui, "Open in the Find window").clicked();
                        });
                    } else {
                        ui.label(RichText::new(under).color(p.faint).size(12.0));
                    }
                },
            );
        });
        if to_window {
            let hits = self
                .list
                .drain(..)
                .filter_map(|f| if let Found::Hit(h) = f { Some(h) } else { None })
                .collect();
            ide.found = crate::ide::Found {
                title: format!("\"{}\"", self.what),
                hits,
                busy: false,
            };
            ide.show_window("find");
        } else if done {
            self.choose(ide);
        }
        let open = keep && !escaped && !done && !to_window;
        if !open {
            self.stop.store(true, Ordering::Relaxed);
        }
        open
    }
}

/// A line of code with the found part marked.
pub fn hit_text(ui: &Ui, h: &Hit, at: egui::Pos2, width: f32) {
    let p = theme::p();
    let lead = h.text.chars().take_while(|c| c.is_whitespace()).count().min(h.start);
    let part = |a: usize, b: usize| h.text.chars().skip(a).take(b.saturating_sub(a)).collect::<String>();
    // A long line shows what is around the place.
    let from = if h.start - lead > 60 { h.start - 40 } else { lead };
    let mut job = egui::text::LayoutJob::default();
    let f = |c: Color32| egui::TextFormat::simple(theme::mono(12.5), c);
    job.append(&part(from, h.start), 0.0, f(p.dim));
    let mut mark = f(p.text);
    mark.background = p.found;
    job.append(&part(h.start, h.end), 0.0, mark);
    job.append(&part(h.end, h.end + 200), 0.0, f(p.dim));
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(20.0));
    let g = ui.painter().layout_job(job);
    ui.painter().galley(at - vec2(0.0, g.size().y / 2.0), g, p.text);
}

// ---- settings ---------------------------------------------------------------

#[derive(Default)]
pub struct Settings {
    page: usize,
    want: &'static str,
    filter: String,
    /// The action that waits for a new shortcut.
    listening: Option<String>,
    /// Words in the field over the pages: only the pages that have them are listed.
    search: String,
    first: bool,
    /// The settings as they were when the dialog opened or Apply was pressed: Cancel goes back to them.
    kept: Option<daedalus_platform::settings::Settings>,
    /// Git's own settings, read when its page is first shown and written on OK or Apply.
    git: Option<GitDraft>,
}

struct GitDraft {
    was: git::Identity,
    now: git::Identity,
    version: Option<String>,
    error: String,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Appearance,
    System,
    Keymap,
    Editor,
    CodeEditing,
    Font,
    Scheme,
    CodeStyle,
    Encodings,
    LiveTemplates,
    FileTypes,
    InlayHints,
    OnSave,
    Plugins,
    Git,
    Terminal,
    /// A page of a plugin, by its place in `settings_pages`.
    Plugin(usize),
}

/// A page of Settings, listed under its group as WebStorm does.
struct Page {
    group: &'static str,
    /// The page it is listed under, folded with it: Code Style › JavaScript.
    parent: &'static str,
    name: &'static str,
    /// What the search finds it by, besides its name: the words of its settings.
    words: &'static str,
    kind: Kind,
}

fn pages(ide: &Ide) -> Vec<Page> {
    let page = |group, name, words, kind| Page {
        group,
        parent: "",
        name,
        words,
        kind,
    };
    let mut all = vec![
        page(
            "Appearance & Behavior",
            "Appearance",
            "colours colors theme themes dark light high contrast toolbar system accent size zoom scale whole \
             window title bar file font interface menus icons icon pack",
            Kind::Appearance,
        ),
        page(
            "Appearance & Behavior",
            "System Settings",
            "startup start open last project reopen splash screen saving save by itself autosave focus run updates check for updates new version release",
            Kind::System,
        ),
        page("", "Keymap", "keymap shortcuts keys keyboard", Kind::Keymap),
        page(
            "Editor",
            "General",
            "line numbers indentation guides whitespace spaces tabs problems errors warnings line end error lens soft wrap sticky lines first line function scrolling inlay hints types \
             parameter names git blame who wrote author",
            Kind::Editor,
        ),
        page(
            "Editor",
            "Code Editing",
            "brackets quotes close pair pairs surround selection home caret tab expand abbreviation emmet typing",
            Kind::CodeEditing,
        ),
        page(
            "Editor",
            "Font",
            "font fonts family size line height text code ligatures monospaced folder installed fallback letters missing chinese japanese korean cjk",
            Kind::Font,
        ),
        page(
            "Editor",
            "Color Scheme",
            "colours colors scheme code keyword string comment syntax highlighting editor theme",
            Kind::Scheme,
        ),
        page(
            "Editor",
            "Code Style",
            "code style indent indentation spaces tabs tab size width line length wrap editorconfig separator lf crlf final newline trim quotes semicolons",
            Kind::CodeStyle,
        ),
        page(
            "Editor",
            "File Encodings",
            "encoding encodings utf-8 utf8 bom byte order mark line separator lf crlf new files",
            Kind::Encodings,
        ),
        page(
            "Editor",
            "Live Templates",
            "live templates snippets abbreviation abbreviations tab log console expand code",
            Kind::LiveTemplates,
        ),
        page(
            "Editor",
            "File Types",
            "file types associations patterns extensions language open as ignored ignore hide files folders",
            Kind::FileTypes,
        ),
        page(
            "Editor",
            "Inlay Hints",
            "inlay hints types parameter names parameters enum values return types",
            Kind::InlayHints,
        ),
        page(
            "Editor",
            "On Save",
            "file saved save reformat format spaces ends of lines trailing line break newline",
            Kind::OnSave,
        ),
        page("", "Plugins", "plugins extensions language servers", Kind::Plugins),
        page(
            "Version Control",
            "Git",
            "git name e-mail email identity author commits version",
            Kind::Git,
        ),
    ];
    for (i, p) in ide.settings_pages.iter().enumerate() {
        // "Code Style › JavaScript": a page of a plugin under one of the IDE's.
        let (parent, name) = p.name.split_once(" › ").unwrap_or(("", p.name));
        all.push(Page {
            parent,
            ..page(p.group, name, p.words, Kind::Plugin(i))
        });
    }
    all.push(page("Tools", "Terminal", "terminal shell login", Kind::Terminal));
    all
}

/// How tall a page of Settings is: the dialog is about 720 high where the screen allows.
pub fn page_height(ctx: &egui::Context) -> f32 {
    (ctx.content_rect().height() - 200.0).clamp(140.0, 560.0)
}

/// The key a folded group or page is remembered by.
fn fold_key(group: &str, page: &str) -> String {
    if page.is_empty() {
        group.to_string()
    } else {
        format!("{group}/{page}")
    }
}

impl Settings {
    pub fn page(name: &'static str) -> Self {
        Self {
            want: name,
            first: true,
            ..Self::default()
        }
    }

    /// Git's settings differ from what was read.
    fn git_changed(&self) -> bool {
        self.git.as_ref().is_some_and(|g| g.now != g.was)
    }

    /// Writes Git's settings if they changed. On failure the page says why.
    fn write_git(&mut self, ide: &Ide) -> bool {
        let Some(g) = self.git.as_mut() else { return true };
        if g.now == g.was {
            return true;
        }
        match git::set_identity(&ide.env, None, &g.was, &g.now) {
            Ok(()) => {
                g.was = g.now.clone();
                g.error.clear();
                true
            }
            Err(e) => {
                g.error = e;
                false
            }
        }
    }
}

impl Dialog for Settings {
    fn show(&mut self, ui: &mut Ui, ide: &mut Ide) -> bool {
        let before = ide.settings.clone();
        let all = pages(ide);
        if !self.want.is_empty() {
            self.page = all.iter().position(|p| p.name == self.want).unwrap_or(0);
            self.want = "";
        }
        let kept = self.kept.get_or_insert_with(|| ide.settings.clone()).clone();
        // The pages that have the words of the search; a shortcut's name finds Keymap.
        let words = self.search.trim().to_lowercase();
        let shown: Vec<usize> = (0..all.len())
            .filter(|&i| {
                let p = &all[i];
                words.is_empty()
                    || p.name.to_lowercase().contains(&words)
                    || p.group.to_lowercase().contains(&words)
                    || p.words.contains(&words)
                    || (p.kind == Kind::Keymap && ide.actions.iter().any(|a| a.name.to_lowercase().contains(&words)))
            })
            .collect();
        if !shown.is_empty() && !shown.contains(&self.page) {
            // A page whose own settings have the words comes before Keymap, which has
            // them only in the names of actions.
            self.page = shown
                .iter()
                .copied()
                .find(|&i| all[i].kind != Kind::Keymap)
                .unwrap_or(shown[0]);
        }
        let (mut ok, mut apply, mut cancel) = (false, false, false);
        let width = (ui.ctx().content_rect().width() - 60.0).min(1100.0);
        let side = if width > 900.0 { 250.0 } else { 210.0 };
        // Short windows and large sizes keep OK and Cancel on the screen.
        let tall = page_height(ui.ctx());
        // While searching every group is open, so what was found shows.
        let closed: Vec<String> = if words.is_empty() {
            ide.memory.settings_closed.clone()
        } else {
            Vec::new()
        };
        let mut toggle: Option<String> = None;
        let keep = modal(ui, "settings", width, "Settings", |ui| {
            let p = theme::p();
            // As in WebStorm: a line between the pages and the page, from the title down to
            // a line across the dialog over the buttons.
            let top = ui.cursor().top() - 4.0;
            let left = ui.max_rect().left();
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(side);
                    ui.spacing_mut().item_spacing.y = 1.0;
                    let id = Id::unique("settings search");
                    focus_once(ui, id, &mut self.first);
                    field(ui, id, &mut self.search, "Search settings", side);
                    ui.add_space(6.0);
                    if shown.is_empty() {
                        ui.label(RichText::new("Nothing found").color(p.dim));
                    }
                    // As tall as the page beside it; the rest scrolls.
                    ScrollArea::vertical()
                        .id_salt("settings pages")
                        .max_height(tall + 30.0)
                        .show(ui, |ui| {
                            ui.set_width(side);
                            let mut group = "";
                            for &i in &shown {
                                let page = &all[i];
                                if !page.group.is_empty() && page.group != group {
                                    // The group, with its pages under it unless it is folded.
                                    let open = !closed.contains(&fold_key(page.group, ""));
                                    let (r, resp) = row(ui, 28.0, false, page.group);
                                    let arrow = if open { "chevron-down" } else { "chevron-right" };
                                    icons::mono(ui.painter(), arrow, pos2(r.left() + 16.0, r.center().y), 12.0, p.dim);
                                    ui.painter().text(
                                        pos2(r.left() + 28.0, r.center().y),
                                        Align2::LEFT_CENTER,
                                        page.group,
                                        theme::ui(13.0),
                                        p.text,
                                    );
                                    if resp.clicked() {
                                        toggle = Some(fold_key(page.group, ""));
                                        // Opening a group shows its first page.
                                        if !open && all[self.page.min(all.len() - 1)].group != page.group {
                                            self.page = i;
                                            self.listening = None;
                                        }
                                    }
                                }
                                group = page.group;
                                if !page.group.is_empty() && closed.contains(&fold_key(page.group, "")) {
                                    continue;
                                }
                                if !page.parent.is_empty() && closed.contains(&fold_key(page.group, page.parent)) {
                                    continue;
                                }
                                let children = all.iter().any(|c| c.group == page.group && c.parent == page.name);
                                let mut indent = if page.group.is_empty() { 16.0 } else { 40.0 };
                                if !page.parent.is_empty() {
                                    indent += 16.0;
                                }
                                let (r, resp) = row(ui, 28.0, i == self.page, page.name);
                                if children {
                                    // Its own arrow folds the pages under it; the name opens it.
                                    let open = !closed.contains(&fold_key(page.group, page.name));
                                    let arrow = if open { "chevron-down" } else { "chevron-right" };
                                    let at = pos2(r.left() + indent - 12.0, r.center().y);
                                    icons::mono(ui.painter(), arrow, at, 12.0, p.dim);
                                    let hit = Rect::from_center_size(at, vec2(18.0, r.height()));
                                    if resp.clicked() && resp.interact_pointer_pos().is_some_and(|q| hit.contains(q)) {
                                        toggle = Some(fold_key(page.group, page.name));
                                    }
                                }
                                ui.painter().text(
                                    pos2(r.left() + indent, r.center().y),
                                    Align2::LEFT_CENTER,
                                    page.name,
                                    theme::ui(13.0),
                                    p.text,
                                );
                                if resp.clicked() && toggle.is_none() {
                                    self.page = i;
                                    self.listening = None;
                                }
                            }
                        });
                });
                ui.add_space(18.0);
                ui.vertical(|ui| {
                    let w = width - 40.0 - side - 34.0;
                    ui.set_width(w);
                    // Where the page is, as WebStorm shows it over the page: "Editor › Font".
                    let page = &all[self.page.min(all.len() - 1)];
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if !page.group.is_empty() {
                            ui.label(RichText::new(page.group).font(theme::ui(14.0)).color(p.dim));
                            ui.label(RichText::new("›").font(theme::ui(14.0)).color(p.faint));
                        }
                        ui.label(RichText::new(page.name).font(theme::semibold(14.0)).color(p.text));
                    });
                    ui.add_space(4.0);
                    let kind = page.kind;
                    // The settings that have the words of the search are marked, as in WebStorm.
                    widgets::set_found_words(ui, &words);
                    ScrollArea::vertical()
                        .id_salt(self.page)
                        .max_height(tall)
                        .min_scrolled_height(tall)
                        .auto_shrink(false)
                        .show(ui, |ui| {
                            ui.set_min_height(tall - 10.0);
                            ui.set_width(w - 14.0);
                            ui.spacing_mut().item_spacing.y = 7.0;
                            match kind {
                                Kind::Appearance => appearance(ui, ide),
                                Kind::System => system(ui, ide),
                                Kind::Keymap => self.keymap(ui, ide),
                                Kind::Editor => editor(ui, ide),
                                Kind::CodeEditing => crate::settings_pages::code_editing(ui, ide),
                                Kind::CodeStyle => crate::settings_pages::code_style(ui, ide),
                                Kind::Encodings => crate::settings_pages::encodings(ui, ide),
                                Kind::LiveTemplates => crate::settings_pages::live_templates(ui, ide),
                                Kind::FileTypes => crate::settings_pages::file_types(ui, ide),
                                Kind::InlayHints => crate::settings_pages::inlay_hints(ui, ide),
                                Kind::Font => font(ui, ide),
                                Kind::Scheme => scheme(ui, ide),
                                Kind::OnSave => on_save(ui, ide),
                                Kind::Plugins => plugins(ui, ide),
                                Kind::Git => self.git_page(ui, ide),
                                Kind::Terminal => terminal(ui, ide),
                                Kind::Plugin(n) => {
                                    if let Some(p) = ide.settings_pages.get(n).copied() {
                                        (p.ui)(ui, ide);
                                    }
                                }
                            }
                        });
                    widgets::set_found_words(ui, "");
                });
            });
            ui.add_space(8.0);
            let low = ui.cursor().top();
            let edge = Stroke::new(1.0, p.line);
            ui.painter().vline(left + side + 9.0, top..=low, edge);
            ui.painter().hline(left - 20.0..=left + width - 20.0, low, edge);
            // Changes show at once; Cancel puts back what was there, OK and Apply keep them.
            let changed = ide.settings != kept || self.git_changed() || !ide.settings_files.is_empty();
            buttons(ui, |ui| {
                ok = button(ui, "OK", Look::Main).clicked();
                ui.add_enabled_ui(changed, |ui| {
                    apply = button(ui, "Apply", Look::Plain).clicked();
                });
                cancel = button(ui, "Cancel", Look::Plain).clicked();
            });
        });
        if let Some(key) = toggle {
            let c = &mut ide.memory.settings_closed;
            if let Some(at) = c.iter().position(|k| *k == key) {
                c.remove(at);
            } else {
                c.push(key);
            }
            ide.memory.save(&ide.env.config).ok();
        }
        if (apply || ok)
            && let Err(e) = crate::settings_pages::write_files(ide)
        {
            ok = false;
            ide.note(Tone::Error, "A file of the settings was not written", &e);
        }
        if apply && self.write_git(ide) {
            self.kept = Some(ide.settings.clone());
        }
        // Git's settings that cannot be written keep the dialog open, on their page.
        if ok && !self.write_git(ide) {
            ok = false;
            self.page = all.iter().position(|p| p.kind == Kind::Git).unwrap_or(self.page);
        }
        // Closed without OK (Cancel, Escape, the cross): as it was; Git's draft is not written.
        if (cancel || !keep) && !ok {
            ide.settings = kept;
            ide.settings_files.clear();
        }
        if ide.settings != before {
            ide.apply_look();
            ide.save_settings();
        }
        keep && !ok && !cancel
    }
}

/// One of a few, as a row of buttons; the chosen one is marked.
pub fn choice<T: PartialEq + Copy>(ui: &mut Ui, now: &mut T, all: &[(T, &str)]) {
    let p = theme::p();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (v, name) in all {
            let on = *now == *v;
            let g = ui.painter().layout_no_wrap((*name).into(), theme::ui(13.0), p.text);
            let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 26.0, 28.0), Sense::click());
            let edge = if on {
                Stroke::new(1.5, p.accent)
            } else {
                Stroke::new(1.0, p.field_edge)
            };
            let fill = if on {
                p.selected
            } else if resp.hovered() {
                p.hover
            } else {
                Color32::TRANSPARENT
            };
            ui.painter()
                .rect(r, theme::R_PILL, fill, edge, egui::StrokeKind::Inside);
            if resp.has_focus() {
                ui.painter().rect_stroke(
                    r.expand(3.0),
                    theme::R_PILL,
                    Stroke::new(1.5, p.focus),
                    egui::StrokeKind::Inside,
                );
            }
            ui.painter().galley(r.center() - g.size() / 2.0, g, p.text);
            if resp.gained_focus() {
                resp.scroll_to_me(None);
            }
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, *name));
            if resp.clicked() {
                *now = *v;
            }
        }
    });
}

fn slider(ui: &mut Ui, label: &str, v: &mut f32, range: std::ops::RangeInclusive<f32>, step: f64) {
    ui.horizontal(|ui| {
        // The name on the left, like every other setting.
        ui.allocate_ui_with_layout(vec2(150.0, 24.0), Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_min_width(150.0);
            let under = ui.painter().add(egui::Shape::Noop);
            let r = ui.label(label);
            let font = ui.style().text_styles[&egui::TextStyle::Body].clone();
            widgets::mark_found(ui, under, label, r.rect.left_top(), &font);
        });
        // A rail that shows, filled in the product's colour up to a round handle.
        let p = theme::p();
        let v_ = ui.visuals_mut();
        v_.widgets.inactive.bg_fill = p.selected_idle;
        v_.widgets.inactive.corner_radius = egui::CornerRadius::same(3);
        v_.selection.bg_fill = p.accent;
        v_.slider_trailing_fill = true;
        v_.handle_shape = egui::style::HandleShape::Circle;
        ui.add(
            Slider::new(v, range)
                .step_by(step)
                .fixed_decimals(if step < 1.0 { 2 } else { 0 }),
        );
    });
}

/// Accent colours to pick from, besides the theme's own.
const ACCENTS: [(&str, &str); 7] = [
    ("#3574f0", "Blue"),
    ("#5b7bff", "Indigo"),
    ("#8b5cf6", "Violet"),
    ("#e0518a", "Pink"),
    ("#e08a55", "Orange"),
    ("#2ba84a", "Green"),
    ("#14a3b8", "Teal"),
];

fn appearance(ui: &mut Ui, ide: &mut Ide) {
    let p = theme::p();
    name_label(ui, "Theme");
    theme_cards(ui, ide);
    let system_dark = ui.ctx().system_theme() != Some(egui::Theme::Light);
    let mut follow = ide.settings.theme == SYSTEM_THEME;
    if check(ui, &mut follow, "Follow the system: Dark or Light as it is").changed() {
        ide.settings.theme = if follow {
            SYSTEM_THEME.into()
        } else if system_dark {
            "dark".into()
        } else {
            "light".into()
        };
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(18.0, 6.0);
        let dir = crate::looks::themes_dir(&ide.env.config);
        if widgets::link(ui, "Open the themes folder").clicked() {
            let opened = std::fs::create_dir_all(&dir)
                .map_err(|e| e.to_string())
                .and_then(|()| daedalus_platform::process::open_with_system(&dir));
            if let Err(e) = opened {
                ide.note(Tone::Error, "The themes folder was not opened", &e);
            }
        }
        if widgets::link(ui, "Read the themes again").clicked() {
            ide.looks.read(&ide.registry, &ide.env.config);
            ide.looks.told.clear();
            ide.apply_look();
        }
        if widgets::link(ui, "Import a theme file…").clicked() {
            let from = ide.env.home.clone();
            let chooser = Folder::file("Import a Theme File", "Import", &from, ".toml", import_theme_file);
            ide.dialogs.push(Box::new(chooser));
        }
        if widgets::link(ui, "Save these colours as a theme file").clicked() {
            save_theme_file(ide, &dir);
        }
    });
    ui.label(
        RichText::new("A theme is a .toml file of colours in the themes folder; see docs/themes.md.")
            .color(p.faint)
            .font(theme::ui(12.0)),
    );
    ui.add_space(8.0);
    name_label(ui, "Accent colour");
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let now = ide.settings.accent.clone();
        if widgets::swatch(ui, None, now.is_empty(), "The theme's own").clicked() {
            ide.settings.accent.clear();
        }
        for (hex, name) in ACCENTS {
            if widgets::swatch(ui, theme::parse(hex), now.eq_ignore_ascii_case(hex), name).clicked() {
                ide.settings.accent = hex.into();
            }
        }
        ui.add_space(8.0);
        let mut c = theme::parse(&now).unwrap_or(p.accent);
        let custom = !now.is_empty() && !ACCENTS.iter().any(|(h, _)| now.eq_ignore_ascii_case(h));
        if egui::widgets::color_picker::color_edit_button_srgba(ui, &mut c, egui::widgets::color_picker::Alpha::Opaque)
            .on_hover_text("Any colour")
            .changed()
        {
            ide.settings.accent = theme::hex(c);
        }
        if custom {
            ui.label(RichText::new(&now).color(p.dim).font(theme::mono(12.0)));
        }
    });
    ui.add_space(8.0);
    name_label(ui, "Icons");
    icon_packs(ui, ide);
    ui.add_space(8.0);
    name_label(ui, "Font of menus and windows");
    font_choice(ui, ide, FontFor::Ui);
    slider(ui, "Size", &mut ide.settings.ui_font_size, 11.0..=17.0, 1.0);
    ui.add_space(8.0);
    name_label(ui, "Size of the whole window");
    choice(
        ui,
        &mut ide.settings.zoom,
        &[
            (0.9, "90 %"),
            (1.0, "100 %"),
            (1.1, "110 %"),
            (1.25, "125 %"),
            (1.5, "150 %"),
        ],
    );
    ui.add_space(8.0);
    name_label(ui, "Window");
    check(ui, &mut ide.settings.system_title_bar, "Use the system title bar");
}

/// The icon pack, a row of its icons as they look, and where packs go.
fn icon_packs(ui: &mut Ui, ide: &mut Ide) {
    let p = theme::p();
    let all = crate::looks::packs(&ide.registry, &ide.env.config);
    let names: Vec<String> = all.iter().map(|(_, n)| n.clone()).collect();
    let now = all
        .iter()
        .find(|(id, _)| *id == ide.settings.icons)
        .map_or_else(|| ide.settings.icons.clone(), |(_, n)| n.clone());
    ui.horizontal(|ui| {
        if let Some(i) = widgets::dropdown(ui, Id::unique("icon pack"), &now, &names, 220.0) {
            ide.settings.icons = all[i].0.clone();
        }
        ui.add_space(10.0);
        // The pack in use, as it draws.
        for name in [
            "folder", "file", "search", "settings", "run", "branch", "terminal", "bookmark",
        ] {
            let (r, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
            icons::color(ui.painter(), name, r.center(), 16.0, p.dim);
        }
    });
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 18.0;
        let dir = crate::looks::icons_dir(&ide.env.config);
        if widgets::link(ui, "Open the icons folder").clicked() {
            let opened = std::fs::create_dir_all(&dir)
                .map_err(|e| e.to_string())
                .and_then(|()| daedalus_platform::process::open_with_system(&dir));
            if let Err(e) = opened {
                ide.note(Tone::Error, "The icons folder was not opened", &e);
            }
        }
        if widgets::link(ui, "Read the icons again").clicked() {
            ide.looks.pack_now = "\u{0}".into();
            ide.apply_icons();
        }
    });
    ui.label(
        RichText::new("A pack is a folder of SVG files in the icons folder, named as the icons they replace.")
            .color(p.faint)
            .font(theme::ui(12.0)),
    );
}

/// Every theme as a small picture of the window; the chosen one is marked.
fn theme_cards(ui: &mut Ui, ide: &mut Ide) {
    let p = theme::p();
    let (w, h) = (152.0, 96.0);
    let per_row = (((ui.available_width() + 12.0) / (w + 12.0)).floor() as usize).max(1);
    let choices = ide.looks.themes.clone();
    for row in choices.chunks(per_row) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            for c in row {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    let (r, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
                    let on = ide.settings.theme == c.id;
                    match &c.file {
                        Ok(file) => {
                            let accent = theme::parse(&ide.settings.accent);
                            let (t, _) = theme::build(&c.id, file, accent);
                            preview(ui, r, &t);
                        }
                        Err(_) => {
                            ui.painter().rect_filled(r, 8.0, p.hover);
                            icons::mono(ui.painter(), "warning", r.center(), 20.0, p.yellow);
                        }
                    }
                    let edge = if on {
                        Stroke::new(2.0, p.accent)
                    } else if resp.hovered() {
                        Stroke::new(1.0, p.dim)
                    } else {
                        Stroke::new(1.0, p.edge)
                    };
                    ui.painter().rect_stroke(r, 8.0, edge, egui::StrokeKind::Inside);
                    if resp.has_focus() {
                        ui.painter().rect_stroke(
                            r.expand(3.0),
                            10.0,
                            Stroke::new(1.5, p.focus),
                            egui::StrokeKind::Inside,
                        );
                    }
                    if resp.gained_focus() {
                        resp.scroll_to_me(None);
                    }
                    let name = &c.name;
                    let color = if c.file.is_ok() { p.text } else { p.dim };
                    ui.label(RichText::new(name).color(color));
                    let resp = match &c.file {
                        Err(e) => resp.on_hover_text(format!("It cannot be read: {e}")),
                        Ok(_) => match &c.source {
                            crate::looks::Source::File(path) => resp.on_hover_text(ide.env.short(path)),
                            crate::looks::Source::Plugin => resp.on_hover_text("From a plugin"),
                            crate::looks::Source::BuiltIn => resp,
                        },
                    };
                    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, name));
                    if resp.clicked() && c.file.is_ok() {
                        ide.settings.theme = c.id.clone();
                    }
                });
            }
        });
        ui.add_space(4.0);
    }
}

/// The colours in use, every one written out, as a new file of the themes folder.
/// Copies a theme file into the themes folder and puts it in use; a file that is
/// not a theme is told and not copied.
fn import_theme_file(ide: &mut Ide, from: &str) {
    let from = Path::new(from);
    let read = std::fs::read_to_string(from)
        .map_err(|e| e.to_string())
        .and_then(|text| daedalus_platform::themes::ThemeFile::parse(&text).map(|t| (t, text)));
    let (file, text) = match read {
        Ok(t) => t,
        Err(e) => {
            let name = from.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
            ide.note(Tone::Error, "The theme was not imported", &format!("{name}: {e}"));
            return;
        }
    };
    let dir = crate::looks::themes_dir(&ide.env.config);
    let stem = daedalus_platform::themes::file_name(&file.name);
    let (mut path, mut n) = (dir.join(format!("{stem}.toml")), 2);
    while path.exists() {
        path = dir.join(format!("{stem}-{n}.toml"));
        n += 1;
    }
    let written = std::fs::create_dir_all(&dir)
        .map_err(|e| e.to_string())
        .and_then(|()| project::write_file(&path, &text));
    match written {
        Ok(()) => {
            ide.looks.read(&ide.registry, &ide.env.config);
            if let Some(id) = path.file_stem().and_then(|s| s.to_str()) {
                ide.settings.theme = format!("file:{id}");
                ide.settings.scheme.clear();
            }
            // Chosen from a dialog over Settings, so it is put in use here.
            ide.apply_look();
            ide.note(
                Tone::Info,
                "The theme was imported",
                &format!("{} is in use.", file.name),
            );
        }
        Err(e) => ide.note(Tone::Error, "The theme was not imported", &e),
    }
}

fn save_theme_file(ide: &mut Ide, dir: &Path) {
    let mut file = theme::export(theme::theme());
    file.name = format!("My {}", file.name.trim_start_matches("My "));
    let stem = daedalus_platform::themes::file_name(&file.name);
    let (mut path, mut n) = (dir.join(format!("{stem}.toml")), 2);
    while path.exists() {
        path = dir.join(format!("{stem}-{n}.toml"));
        n += 1;
    }
    let written = std::fs::create_dir_all(dir)
        .map_err(|e| e.to_string())
        .and_then(|()| project::write_file(&path, &file.to_text()));
    match written {
        Ok(()) => {
            ide.looks.read(&ide.registry, &ide.env.config);
            if let Some(id) = path.file_stem().and_then(|s| s.to_str()) {
                ide.settings.theme = format!("file:{id}");
                ide.settings.scheme.clear();
            }
            let at = ide.env.short(&path);
            ide.note(
                Tone::Info,
                "The theme was saved",
                &format!("{at}: change its colours there, then Read the themes again."),
            );
        }
        Err(e) => ide.note(Tone::Error, "The theme was not saved", &e),
    }
}

/// The kinds of code one can colour, as the page lists them.
const CODE_KINDS: [(&str, &str); 14] = [
    ("keyword", "Keyword"),
    ("string", "String"),
    ("escape", "Escape in a string"),
    ("number", "Number"),
    ("comment", "Comment"),
    ("function", "Function"),
    ("type", "Type"),
    ("constant", "Constant"),
    ("property", "Property"),
    ("variable", "Variable"),
    ("tag", "Tag"),
    ("attribute", "Attribute"),
    ("text", "Other text"),
    ("heading", "Heading (Markdown)"),
];

/// Some code and the kind of each piece, to show the colours.
const SCHEME_SAMPLE: &[&[(&str, &str)]] = &[
    &[("// Every price, once per item", "comment")],
    &[
        ("export ", "keyword"),
        ("function ", "keyword"),
        ("total", "function"),
        ("(", "text"),
        ("cart", "variable"),
        (") {", "text"),
    ],
    &[
        ("  const ", "keyword"),
        ("LIMIT", "constant"),
        (" = ", "text"),
        ("100", "number"),
        (";", "text"),
    ],
    &[
        ("  return ", "keyword"),
        ("cart", "variable"),
        (".", "text"),
        ("items", "property"),
        (".", "text"),
        ("map", "function"),
        ("(", "text"),
        ("i", "variable"),
        (" => ", "text"),
        ("i", "variable"),
        (".", "text"),
        ("price", "property"),
        (");", "text"),
    ],
    &[("}", "text")],
    &[
        ("<", "text"),
        ("Cart ", "tag"),
        ("title", "attribute"),
        ("=", "text"),
        ("\"Shop\\n\"", "string"),
        (" />", "text"),
    ],
];

fn scheme(ui: &mut Ui, ide: &mut Ide) {
    let p = theme::p();
    name_label(ui, "Colours of the editor");
    let mut names = vec!["The theme's own".to_string()];
    names.extend(
        ide.looks
            .themes
            .iter()
            .filter(|c| c.file.is_ok())
            .map(|c| c.name.clone()),
    );
    let ids: Vec<String> = std::iter::once(String::new())
        .chain(ide.looks.themes.iter().filter(|c| c.file.is_ok()).map(|c| c.id.clone()))
        .collect();
    let now = ids
        .iter()
        .position(|i| *i == ide.settings.scheme)
        .and_then(|i| names.get(i))
        .cloned()
        .unwrap_or_else(|| names[0].clone());
    if let Some(i) = widgets::dropdown(ui, Id::unique("scheme"), &now, &names, 280.0) {
        ide.settings.scheme = ids[i].clone();
    }
    ui.add_space(8.0);
    // The code as it will look, in the editor's colours.
    let t = theme::theme();
    let size = ide.settings.font_size;
    let step = (size * 1.5).round();
    let (r, _) = ui.allocate_exact_size(
        vec2(ui.available_width(), step * SCHEME_SAMPLE.len() as f32 + 20.0),
        Sense::hover(),
    );
    ui.painter().rect(
        r,
        6.0,
        t.editor.editor,
        Stroke::new(1.0, p.line),
        egui::StrokeKind::Inside,
    );
    let clip = ui.painter().with_clip_rect(r.shrink(1.0));
    let colour = |k: &str| t.code[theme::KINDS.iter().position(|(n, _)| *n == k).unwrap_or(0)];
    for (n, line) in SCHEME_SAMPLE.iter().enumerate() {
        let mut job = egui::text::LayoutJob::default();
        for (piece, k) in *line {
            job.append(piece, 0.0, egui::TextFormat::simple(theme::mono(size), colour(k)));
        }
        let g = ui.painter().layout_job(job);
        let y = r.top() + 10.0 + step * n as f32 + (step - g.size().y) / 2.0;
        clip.galley(pos2(r.left() + 14.0, y), g, t.editor.text);
    }
    ui.add_space(8.0);
    name_label(ui, "Colours of code");
    egui::Grid::new("code colours")
        .num_columns(3)
        .spacing(vec2(14.0, 4.0))
        .show(ui, |ui| {
            for (k, name) in CODE_KINDS {
                let i = theme::KINDS.iter().position(|(n, _)| *n == k).unwrap_or(0);
                let mut c = t.code[i];
                ui.label(name);
                if egui::widgets::color_picker::color_edit_button_srgba(
                    ui,
                    &mut c,
                    egui::widgets::color_picker::Alpha::Opaque,
                )
                .changed()
                {
                    ide.settings.code_colors.insert(k.to_string(), theme::hex(c));
                }
                if ide.settings.code_colors.contains_key(k) {
                    if widgets::link(ui, "As the theme").clicked() {
                        ide.settings.code_colors.remove(k);
                    }
                } else {
                    ui.label("");
                }
                ui.end_row();
            }
        });
    if !ide.settings.code_colors.is_empty() && widgets::link(ui, "Every colour as the theme has it").clicked() {
        ide.settings.code_colors.clear();
    }
}

fn system(ui: &mut Ui, ide: &mut Ide) {
    let s = &mut ide.settings;
    name_label(ui, "Startup");
    check(ui, &mut s.reopen_project, "Open the last project when the IDE starts");
    check(ui, &mut s.splash, "Show the splash screen while the IDE starts");
    ui.add_space(8.0);
    name_label(ui, "Open a project, while another is open, in");
    let mut way: &str = match s.open_project_in.as_str() {
        "this" => "this",
        "new" => "new",
        _ => "ask",
    };
    choice(
        ui,
        &mut way,
        &[("this", "This window"), ("new", "A new window"), ("ask", "Ask")],
    );
    if way != s.open_project_in {
        s.open_project_in = way.to_string();
    }
    ui.add_space(8.0);
    name_label(ui, "Saving files");
    check(
        ui,
        &mut s.autosave,
        "Save by itself when the IDE loses the focus and before a run",
    );
    ui.add_space(8.0);
    name_label(ui, "Updates");
    check(
        ui,
        &mut s.check_updates,
        "Check once a day for a newer version (asks GitHub's release page; sends nothing else)",
    );
}

fn editor(ui: &mut Ui, ide: &mut Ide) {
    let s = &mut ide.settings;
    check(ui, &mut s.line_numbers, "Line numbers");
    check(ui, &mut s.indent_guides, "Lines that show the indentation");
    check(ui, &mut s.show_whitespace, "Show spaces and tabs");
    check(
        ui,
        &mut s.problems_at_line_end,
        "Show a line's error or warning after its end",
    );
    check(
        ui,
        &mut s.soft_wrap,
        "Soft-wrap long lines (each file can be changed in View)",
    );
    check(
        ui,
        &mut s.sticky_lines,
        "Keep the first line of a function in sight while scrolling",
    );
    check(ui, &mut s.inlay_hints, "Types and parameter names in the code");
    check(
        ui,
        &mut s.line_authors,
        "Who wrote the line of the caret, and when (Git)",
    );
}

/// A few lines of code in the editor's font, as they will look.
const SAMPLE: &str = "function total(cart) {\n  // Every price, once per item: Größe, 价格, Ωμέγα\n  return cart.reduce((sum, item) => sum + item.price, 0);\n}";

fn font(ui: &mut Ui, ide: &mut Ide) {
    name_label(ui, "Font");
    font_choice(ui, ide, FontFor::Code);
    ui.add_space(4.0);
    ui.label(RichText::new("Fallback font, for letters the font lacks").color(theme::p().dim));
    font_choice(ui, ide, FontFor::Fallback);
    ui.add_space(4.0);
    let s = &mut ide.settings;
    slider(ui, "Font size", &mut s.font_size, 9.0..=28.0, 1.0);
    slider(ui, "Line height", &mut s.line_height, 1.2..=2.2, 0.05);
    check(
        ui,
        &mut s.ligatures,
        "Ligatures: signs such as => and != drawn as one, in fonts that have them",
    );
    ui.add_space(8.0);
    let p = theme::p();
    let size = s.font_size;
    let step = (size * s.line_height).round();
    let width = ui.available_width();
    let lines = SAMPLE.lines().count() as f32;
    let (r, _) = ui.allocate_exact_size(vec2(width, step * lines + 24.0), Sense::hover());
    let t = theme::theme();
    ui.painter().rect(
        r,
        6.0,
        t.editor.editor,
        Stroke::new(1.0, p.line),
        egui::StrokeKind::Inside,
    );
    let clip = ui.painter().with_clip_rect(r.shrink(1.0));
    for (n, line) in SAMPLE.lines().enumerate() {
        let mut job = egui::text::LayoutJob::default();
        theme::append_code(
            &mut job,
            line,
            egui::TextFormat::simple(theme::mono(size), t.editor.text),
            s.ligatures,
        );
        let g = ui.painter().layout_job(job);
        let y = r.top() + 12.0 + step * n as f32 + (step - g.size().y) / 2.0;
        clip.galley(pos2(r.left() + 14.0, y), g, t.editor.text);
    }
    ui.add_space(8.0);
    fonts_folder(ui, ide);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum FontFor {
    Code,
    Fallback,
    Ui,
}

/// The font of the editor, its fallback or the interface, from the fonts there are.
fn font_choice(ui: &mut Ui, ide: &mut Ide, what: FontFor) {
    let code = what == FontFor::Code;
    let p = theme::p();
    let only_id = Id::unique("only code fonts");
    let mut only = ui.data(|d| d.get_temp::<bool>(only_id)).unwrap_or(true);
    let bundled = match what {
        FontFor::Code => "JetBrains Mono (comes with the IDE)",
        FontFor::Fallback => "Automatic: a font of this computer that has the letter",
        FontFor::Ui => "Inter (comes with the IDE)",
    };
    let Some(families) = ide.looks.families.clone() else {
        ide.find_fonts();
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(RichText::new("Looking for the fonts of this computer…").color(p.dim));
        });
        return;
    };
    let shown: Vec<&crate::fonts::Family> = families.iter().filter(|f| !(code && only) || f.mono).collect();
    let mut items = vec![(bundled.to_string(), "")];
    items.extend(
        shown
            .iter()
            .map(|f| (f.name.clone(), if f.own { "fonts folder" } else { "" })),
    );
    let chosen = match what {
        FontFor::Code => &mut ide.settings.editor_font,
        FontFor::Fallback => &mut ide.settings.editor_fallback,
        FontFor::Ui => &mut ide.settings.ui_font,
    };
    let now = if chosen.is_empty() {
        bundled.to_string()
    } else {
        chosen.clone()
    };
    let id = Id::unique(("font choice", what));
    if let Some(i) = widgets::dropdown_find(ui, id, &now, &items, 360.0) {
        *chosen = if i == 0 { String::new() } else { items[i].0.clone() };
    }
    if code && check(ui, &mut only, "Only code fonts, whose letters are all as wide").changed() {
        ui.data_mut(|d| d.insert_temp(only_id, only));
    }
}

/// Where fonts go to be used without installing them.
fn fonts_folder(ui: &mut Ui, ide: &mut Ide) {
    let p = theme::p();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 18.0;
        let dir = crate::fonts::fonts_dir(&ide.env.config);
        if widgets::link(ui, "Open the fonts folder").clicked() {
            let opened = std::fs::create_dir_all(&dir)
                .map_err(|e| e.to_string())
                .and_then(|()| daedalus_platform::process::open_with_system(&dir));
            if let Err(e) = opened {
                ide.note(Tone::Error, "The fonts folder was not opened", &e);
            }
        }
        if widgets::link(ui, "Look for fonts again").clicked() {
            ide.looks.families = None;
            ide.find_fonts();
        }
    });
    ui.label(
        RichText::new("Font files (.ttf, .otf) in the fonts folder are used without installing them.")
            .color(p.faint)
            .font(theme::ui(12.0)),
    );
}

fn on_save(ui: &mut Ui, ide: &mut Ide) {
    let s = &mut ide.settings;
    name_label(ui, "When a file is saved");
    check(ui, &mut s.format_on_save, "Reformat it");
    check(ui, &mut s.trim_on_save, "Remove spaces at the ends of lines");
    check(ui, &mut s.final_newline, "End it with a line break");
}

fn terminal(ui: &mut Ui, ide: &mut Ide) {
    name_label(ui, "Shell of the terminal");
    let hint = std::env::var("SHELL").unwrap_or_default();
    field(ui, Id::unique("shell"), &mut ide.settings.shell, &hint, 360.0);
    ui.label(RichText::new("Empty is your login shell. It is used for the next terminal.").color(theme::p().dim));
}

fn plugins(ui: &mut Ui, ide: &mut Ide) {
    // As tall as the Settings page it is in, so only its own parts scroll.
    let height = page_height(ui.ctx()) - 16.0;
    crate::plugins::page(ui, ide, height);
}

impl Settings {
    fn git_page(&mut self, ui: &mut Ui, ide: &mut Ide) {
        let p = theme::p();
        let g = self.git.get_or_insert_with(|| {
            let was = git::identity(&ide.env, None);
            GitDraft {
                now: was.clone(),
                was,
                version: git::version(&ide.env),
                error: String::new(),
            }
        });
        match &g.version {
            Some(v) => {
                let at = ide.env.find("git").map(|g| ide.env.short(&g)).unwrap_or_default();
                ui.label(RichText::new(format!("{v}, at {at}")).color(p.dim));
            }
            None => {
                ui.label(RichText::new("Git is not installed. Install it, then start the IDE again.").color(p.red));
                return;
            }
        }
        ui.add_space(8.0);
        name_label(ui, "Name in your commits");
        field(ui, Id::unique("git name"), &mut g.now.name, "Your Name", 360.0);
        name_label(ui, "E-mail in your commits");
        field(ui, Id::unique("git email"), &mut g.now.email, "you@example.com", 360.0);
        ui.add(
            egui::Label::new(
                RichText::new("For every repository on this computer (git config --global). Written on OK or Apply.")
                    .color(p.faint)
                    .font(theme::ui(12.0)),
            )
            .wrap(),
        );
        error(ui, &g.error);
    }
}

impl Settings {
    fn keymap(&mut self, ui: &mut Ui, ide: &mut Ide) {
        let p = theme::p();
        field(
            ui,
            Id::unique("keymap filter"),
            &mut self.filter,
            "Name or shortcut",
            ui.available_width(),
        );
        if let Some(id) = &self.listening {
            let hit = ui.input_mut(|i| {
                let k = i.events.iter().find_map(|e| match e {
                    Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } => Some(Shortcut::of(*key, *modifiers)),
                    _ => None,
                });
                i.events.retain(|e| !matches!(e, Event::Key { .. } | Event::Text(_)));
                k
            });
            if let Some(s) = hit {
                if s.key != Key::Escape {
                    ide.settings.keymap.insert(id.clone(), s.text());
                }
                self.listening = None;
            }
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        let own: BTreeMap<String, String> = ide.settings.keymap.clone();
        let list = ide.actions.clone();
        for (i, a) in list.iter().enumerate() {
            let name = a.name.trim_start_matches('-');
            let keys = ide.keymap.text(i);
            // Its own field first; empty, the words of the search over the pages.
            let f = if self.filter.trim().is_empty() {
                self.search.trim()
            } else {
                self.filter.as_str()
            }
            .to_lowercase();
            if !name.to_lowercase().contains(&f) && !keys.to_lowercase().contains(&f) {
                continue;
            }
            let (r, resp) = row(ui, 28.0, false, name);
            if !ui.is_rect_visible(r) {
                continue;
            }
            ui.painter().text(
                pos2(r.left() + 14.0, r.center().y),
                Align2::LEFT_CENTER,
                name,
                theme::ui(13.0),
                p.text,
            );
            let listening = self.listening.as_ref() == Some(&a.id);
            let changed = own.contains_key(&a.id);
            let clash = !keys.is_empty()
                && list
                    .iter()
                    .enumerate()
                    .any(|(j, _)| j != i && ide.keymap.text(j) == keys);
            let (t, c) = match () {
                () if listening => ("Press the new shortcut…".to_string(), p.link),
                () if clash => (format!("{keys}  (used twice)"), p.yellow),
                () => (keys, if changed { p.link } else { p.dim }),
            };
            ui.painter().text(
                pos2(r.right() - 40.0, r.center().y),
                Align2::RIGHT_CENTER,
                t,
                theme::ui(13.0),
                c,
            );
            if changed {
                let x = Rect::from_center_size(pos2(r.right() - 22.0, r.center().y), vec2(22.0, 22.0));
                let b = ui
                    .interact(x, resp.id.with("reset"), Sense::click())
                    .on_hover_text("As it was");
                icons::mono(
                    ui.painter(),
                    "refresh",
                    x.center(),
                    14.0,
                    if b.hovered() { p.text } else { p.dim },
                );
                if b.clicked() {
                    ide.settings.keymap.remove(&a.id);
                    continue;
                }
            }
            if resp.on_hover_text("Click to change").clicked() {
                self.listening = Some(a.id.clone());
            }
        }
    }
}

// ---- the first start: crate::setup --------------------------------------------

/// A small drawing of the window in a theme's colours: its toolbar, tree and code.
pub(crate) fn preview(ui: &Ui, r: Rect, t: &theme::Theme) {
    use daedalus_platform::syntax::Token;
    let q = ui.painter().with_clip_rect(r);
    let code_of = |k: Token| t.code[theme::KINDS.iter().position(|(_, x)| *x == k).unwrap_or(0)];
    q.rect_filled(r, 8.0, t.ui.panel);
    let bar = Rect::from_min_max(r.min, pos2(r.right(), r.top() + 16.0));
    q.rect_filled(
        bar,
        egui::CornerRadius {
            nw: 8,
            ne: 8,
            sw: 0,
            se: 0,
        },
        t.toolbar.panel,
    );
    for (i, w) in [14.0, 26.0, 18.0].iter().enumerate() {
        q.rect_filled(
            Rect::from_min_size(
                pos2(r.left() + 10.0 + i as f32 * 34.0, bar.center().y - 2.0),
                vec2(*w, 4.0),
            ),
            2.0,
            t.toolbar.dim,
        );
    }
    let ed = Rect::from_min_max(r.min + vec2(66.0, 18.0), r.max - vec2(1.0, 27.0));
    q.rect_filled(ed, 0.0, t.editor.editor);
    for (i, w) in [30.0, 24.0, 36.0, 22.0, 28.0].iter().enumerate() {
        let y = r.top() + 30.0 + i as f32 * 14.0;
        let row = Rect::from_min_size(pos2(r.left() + 12.0 + (i % 3) as f32 * 5.0, y), vec2(*w, 4.0));
        if i == 1 {
            q.rect_filled(row.expand2(vec2(3.0, 3.0)), 2.0, t.ui.selected);
        }
        q.rect_filled(row, 2.0, t.ui.dim);
    }
    let code = [
        (0.0, 26.0, Token::Keyword),
        (30.0, 44.0, Token::Function),
        (12.0, 60.0, Token::String),
        (12.0, 34.0, Token::Text),
        (50.0, 30.0, Token::Number),
        (0.0, 12.0, Token::Comment),
    ];
    let rows = [0.0, 0.0, 1.0, 2.0, 2.0, 3.0];
    for ((x, w, k), y) in code.into_iter().zip(rows) {
        q.rect_filled(
            Rect::from_min_size(ed.min + vec2(14.0 + x, 16.0 + y * 17.0), vec2(w, 5.0)),
            2.0,
            code_of(k),
        );
    }
}

/// Files of the open tabs, and those that were closed, newest first.
impl Ide {
    pub fn recent_files(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = self.seen.iter().rev().filter(|p| p.is_file()).cloned().collect();
        for t in &self.tabs {
            if let (Some(p), Content::Editor(_) | Content::Away) = (&t.path, &t.content)
                && !out.contains(p)
            {
                out.push(p.clone());
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_field_in_a_new_dialog_takes_what_is_typed() {
        let _one = theme::TESTS.lock();
        let ctx = egui::Context::default();
        theme::install(&ctx, Color32::BLUE);
        let (mut first, mut value, mut below) = (true, String::new(), String::new());
        let (id, editor) = (Id::unique("test field"), Id::unique("test editor"));
        for frame in 0..9 {
            let mut input = egui::RawInput::default();
            if frame == 8 {
                input.events.push(Event::Text("moor".into()));
            }
            let mut out = ctx.run_ui(input, |ui| {
                // The editor has the keyboard before the dialog opens.
                field(ui, editor, &mut below, "", 200.0);
                if frame == 1 {
                    ui.memory_mut(|m| m.request_focus(editor));
                }
                if frame >= 4 {
                    modal(ui, "test", 300.0, "Test", |ui| {
                        focus_once(ui, id, &mut first);
                        field(ui, id, &mut value, "", 200.0);
                    });
                }
            });
            out.textures_delta.clear();
        }
        assert_eq!((value.as_str(), below.as_str(), first), ("moor", "", false));
    }
}
