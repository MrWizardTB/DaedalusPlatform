//! Pages of Settings › Editor: Code Editing, Inlay Hints, Code Style, File Types,
//! File Encodings and Live Templates. Files they change (a project's
//! `.editorconfig`) are drafts until OK or Apply: see [`file`] and [`set_file`].

use std::path::{Path, PathBuf};

use daedalus_platform::editorconfig;
use daedalus_platform::ext::LiveTemplate;
use egui::{Align2, Id, RichText, Sense, Stroke, Ui, pos2, vec2};

use crate::dialogs::{choice, name_label};
use crate::ide::Ide;
use crate::widgets::{self, Look, button, check, field, icon_button};
use crate::{icons, theme};

/// A file as Settings will write it: its draft, or what is on disk.
pub fn file(ide: &Ide, path: &Path) -> String {
    ide.settings_files
        .get(path)
        .cloned()
        .unwrap_or_else(|| std::fs::read_to_string(path).unwrap_or_default())
}

/// A new text for a file, written on OK or Apply, forgotten on Cancel.
pub fn set_file(ide: &mut Ide, path: &Path, text: String) {
    let on_disk = std::fs::read_to_string(path).unwrap_or_default();
    if text == on_disk {
        ide.settings_files.remove(path);
    } else {
        ide.settings_files.insert(path.to_path_buf(), text);
    }
}

fn note(ui: &mut Ui, s: &str) {
    ui.add(egui::Label::new(RichText::new(s).color(theme::p().faint).font(theme::ui(12.0))).wrap());
}

pub fn code_editing(ui: &mut Ui, ide: &mut Ide) {
    let s = &mut ide.settings;
    name_label(ui, "Typing");
    check(ui, &mut s.pair_brackets, "Close brackets: ( [ { as they are typed");
    check(ui, &mut s.pair_quotes, "Close quotes: \" ' ` as they are typed");
    check(
        ui,
        &mut s.surround_selection,
        "A bracket or quote typed over a selection goes around it",
    );
    ui.add_space(6.0);
    name_label(ui, "Moving the caret");
    check(
        ui,
        &mut s.smart_home,
        "Home goes to the first letter of the line, then to its start",
    );
    ui.add_space(6.0);
    name_label(ui, "Tab");
    check(
        ui,
        &mut s.tab_expands,
        "Tab makes a live template or an abbreviation (Emmet) into code",
    );
}

pub fn inlay_hints(ui: &mut Ui, ide: &mut Ide) {
    let s = &mut ide.settings;
    check(
        ui,
        &mut s.inlay_hints,
        "Show inlay hints: what the language server tells beside the code",
    );
    ui.add_space(4.0);
    ui.add_enabled_ui(s.inlay_hints, |ui| {
        ui.indent("hint kinds", |ui| {
            check(
                ui,
                &mut s.hint_types,
                "Types: of variables, parameters and what functions return",
            );
            check(
                ui,
                &mut s.hint_parameters,
                "Parameter names, before the values given to a function",
            );
            check(ui, &mut s.hint_other, "Other hints, such as the values of enum members");
        });
    });
    ui.add_space(6.0);
    note(
        ui,
        "Which hints there are depends on the language server. They show for the lines in view.",
    );
}

// ---- Code Style --------------------------------------------------------------

/// "All files", then each language of the IDE with its file endings.
fn style_targets(ide: &Ide) -> Vec<(String, String)> {
    let mut out = vec![("All files".to_string(), "*".to_string())];
    let mut seen = std::collections::BTreeSet::new();
    for l in &ide.registry.languages {
        if l.embedded || l.extensions.is_empty() || !seen.insert(l.name) {
            continue;
        }
        let glob = match l.extensions {
            [one] => format!("*.{one}"),
            many => format!("*.{{{}}}", many.join(",")),
        };
        out.push((l.name.to_string(), glob));
    }
    out[1..].sort_by_key(|a| a.0.to_lowercase());
    out
}

/// A label in a column of its own, and its control beside it, on one line.
fn row<R>(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal(|ui| {
        ui.set_min_height(30.0);
        let (r, _) = ui.allocate_exact_size(vec2(230.0, 28.0), Sense::hover());
        ui.painter().text(
            pos2(r.left(), r.center().y),
            Align2::LEFT_CENTER,
            label,
            theme::ui(13.0),
            theme::p().text,
        );
        add(ui)
    })
    .inner
}

/// One property of a section, with "Not set" first.
fn property(
    ui: &mut Ui,
    ide: &mut Ide,
    path: &Path,
    glob: &str,
    key: &str,
    label: &str,
    values: &[(&'static str, &'static str)],
) {
    let text = file(ide, path);
    let had = editorconfig::section(&text, glob).get(key).cloned().unwrap_or_default();
    let mut all: Vec<(&str, &str)> = vec![("", "Not set")];
    all.extend(values.iter().copied());
    let mut now: &str = all.iter().find(|(v, _)| *v == had).map_or("", |(v, _)| v);
    let was = now;
    row(ui, label, |ui| choice(ui, &mut now, &all));
    if now != was {
        let value = (!now.is_empty()).then_some(now);
        set_file(ide, path, editorconfig::set(&text, glob, key, value));
    }
}

/// A number, typed; empty is not set.
fn number(ui: &mut Ui, ide: &mut Ide, path: &Path, glob: &str, key: &str, label: &str, hint: &str) {
    let text = file(ide, path);
    let had = editorconfig::section(&text, glob).get(key).cloned().unwrap_or_default();
    let id = Id::unique(("style number", glob.to_string(), key.to_string()));
    let fid = id.with("f");
    // What is being typed, while it is; else what the file says.
    let focused = ui.memory(|m| m.has_focus(fid));
    let mut typed = if focused {
        ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| had.clone())
    } else {
        had.clone()
    };
    row(ui, label, |ui| {
        let r = field(ui, fid, &mut typed, hint, 80.0);
        if !r.has_focus() {
            ui.data_mut(|d| d.remove::<String>(id));
        }
        if r.changed() {
            typed.retain(|c| c.is_ascii_digit());
            ui.data_mut(|d| d.insert_temp(id, typed.clone()));
            if typed != had && (typed.is_empty() || typed.parse::<u32>().is_ok_and(|n| n > 0)) {
                let value = (!typed.is_empty()).then_some(typed.as_str());
                set_file(ide, path, editorconfig::set(&text, glob, key, value));
            }
        }
    });
}

pub fn code_style(ui: &mut Ui, ide: &mut Ide) {
    let p = theme::p();
    name_label(ui, "When neither .editorconfig nor the file says");
    let mut now: &str = match ide.settings.indent.as_str() {
        "2" => "2",
        "4" => "4",
        "8" => "8",
        "tab" => "tab",
        _ => "",
    };
    let was = now;
    choice(
        ui,
        &mut now,
        &[
            ("", "Language's own"),
            ("2", "2 spaces"),
            ("4", "4 spaces"),
            ("8", "8 spaces"),
            ("tab", "Tabs"),
        ],
    );
    if now != was {
        ide.settings.indent = now.to_string();
    }
    note(ui, "A file already indented keeps its own way.");
    ui.add_space(10.0);
    let Some(root) = ide.project.as_ref().map(|p| p.root.clone()) else {
        name_label(ui, "This project");
        ui.label(RichText::new("Open a project: its code style is kept in its .editorconfig.").color(p.dim));
        return;
    };
    let path = root.join(editorconfig::FILE);
    name_label(ui, "This project's .editorconfig");
    let targets = style_targets(ide);
    let pick_id = Id::unique("code style for");
    let mut at = ui
        .data(|d| d.get_temp::<usize>(pick_id))
        .unwrap_or(0)
        .min(targets.len() - 1);
    let names: Vec<String> = targets.iter().map(|t| t.0.clone()).collect();
    row(ui, "For", |ui| {
        if let Some(i) = widgets::dropdown(ui, Id::unique("code style target"), &names[at], &names, 260.0) {
            at = i;
            ui.data_mut(|d| d.insert_temp(pick_id, at));
        }
        ui.label(
            RichText::new(format!("[{}]", targets[at].1))
                .color(p.faint)
                .font(theme::mono(12.0)),
        );
    });
    let glob = targets[at].1.clone();
    ui.add_space(4.0);
    property(
        ui,
        ide,
        &path,
        &glob,
        "indent_style",
        "Indent with",
        &[("space", "Spaces"), ("tab", "Tabs")],
    );
    number(ui, ide, &path, &glob, "indent_size", "Indent size", "2");
    number(ui, ide, &path, &glob, "tab_width", "Tab width", "4");
    number(ui, ide, &path, &glob, "max_line_length", "Line length", "80");
    property(
        ui,
        ide,
        &path,
        &glob,
        "end_of_line",
        "Line separator",
        &[("lf", "LF"), ("crlf", "CRLF")],
    );
    property(
        ui,
        ide,
        &path,
        &glob,
        "quote_type",
        "Quotes, when the code is formatted",
        &[("single", "Single  ' '"), ("double", "Double  \" \"")],
    );
    property(
        ui,
        ide,
        &path,
        &glob,
        "insert_final_newline",
        "End files with a line break",
        &[("true", "Yes"), ("false", "No")],
    );
    property(
        ui,
        ide,
        &path,
        &glob,
        "trim_trailing_whitespace",
        "Trim spaces at line ends on save",
        &[("true", "Yes"), ("false", "No")],
    );
    ui.add_space(6.0);
    let pending = ide.settings_files.contains_key(&path);
    note(
        ui,
        &if pending {
            format!("{} will be written on OK or Apply.", ide.env.short(&path))
        } else {
            format!(
                "Kept in {}, which other editors and Prettier read too. The editor and Reformat follow it.",
                ide.env.short(&path)
            )
        },
    );
}

// ---- File Types --------------------------------------------------------------

pub fn file_types(ui: &mut Ui, ide: &mut Ide) {
    let p = theme::p();
    name_label(ui, "Files that open as another language");
    let mut languages: Vec<(&'static str, &'static str)> = ide
        .registry
        .languages
        .iter()
        .filter(|l| !l.embedded)
        .map(|l| (l.id, l.name))
        .collect();
    languages.sort_by_key(|l| l.1.to_lowercase());
    languages.dedup_by_key(|l| l.1);
    let names: Vec<String> = languages.iter().map(|l| l.1.to_string()).collect();
    let mut remove = None;
    let rows: Vec<(String, String)> = ide.settings.file_types.clone().into_iter().collect();
    for (pattern, id) in &rows {
        ui.horizontal(|ui| {
            ui.label(RichText::new(pattern).font(theme::mono(13.0)).color(p.text));
            ui.label(RichText::new("opens as").color(p.dim));
            let now = languages.iter().find(|l| l.0 == id).map_or(id.as_str(), |l| l.1);
            if let Some(i) = widgets::dropdown(ui, Id::unique(("file type", pattern.clone())), now, &names, 200.0) {
                ide.settings
                    .file_types
                    .insert(pattern.clone(), languages[i].0.to_string());
            }
            if icon_button(ui, "minus", "Remove", false).clicked() {
                remove = Some(pattern.clone());
            }
        });
    }
    if let Some(r) = remove {
        ide.settings.file_types.remove(&r);
    }
    let new_id = Id::unique("new file type");
    let mut typed = ui.data(|d| d.get_temp::<String>(new_id)).unwrap_or_default();
    ui.horizontal(|ui| {
        field(ui, new_id.with("f"), &mut typed, "*.mdx, Jenkinsfile, .env.*", 220.0);
        ui.data_mut(|d| d.insert_temp(new_id, typed.clone()));
        let ok = !typed.trim().is_empty() && !typed.contains('/');
        ui.add_enabled_ui(ok, |ui| {
            if let Some(i) = widgets::dropdown(ui, Id::unique("new file type language"), "Opens as…", &names, 200.0) {
                ide.settings
                    .file_types
                    .insert(typed.trim().to_string(), languages[i].0.to_string());
                ui.data_mut(|d| d.remove::<String>(new_id));
            }
        });
    });
    note(
        ui,
        "A name, or a pattern with * at its start or end. It decides the colours, the icon and the language server.",
    );
    ui.add_space(12.0);
    name_label(ui, "Left out of the Project window and of searches");
    let mut remove = None;
    for (i, name) in ide.settings.ignored.iter().enumerate() {
        ui.horizontal(|ui| {
            ui.label(RichText::new(name).font(theme::mono(13.0)).color(p.text));
            if icon_button(ui, "minus", "Show it again", false).clicked() {
                remove = Some(i);
            }
        });
    }
    if let Some(i) = remove {
        ide.settings.ignored.remove(i);
    }
    let new_id = Id::unique("new ignored");
    let mut typed = ui.data(|d| d.get_temp::<String>(new_id)).unwrap_or_default();
    ui.horizontal(|ui| {
        let r = field(ui, new_id.with("f"), &mut typed, "dist, *.log, .cache", 220.0);
        ui.data_mut(|d| d.insert_temp(new_id, typed.clone()));
        let add = button(ui, "Add", Look::Plain).clicked()
            || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
        let name = typed.trim().to_string();
        if add && !name.is_empty() && !name.contains('/') && !ide.settings.ignored.contains(&name) {
            ide.settings.ignored.push(name);
            ui.data_mut(|d| d.remove::<String>(new_id));
        }
    });
    note(
        ui,
        ".git is always left out, and searches leave out what Git ignores and the folders that tools build.",
    );
}

// ---- File Encodings ------------------------------------------------------------

pub fn encodings(ui: &mut Ui, ide: &mut Ide) {
    let s = &mut ide.settings;
    name_label(ui, "New files");
    ui.label(RichText::new("Line separator").color(theme::p().text));
    let mut sep: &str = if s.line_separator == "crlf" { "crlf" } else { "lf" };
    let was = sep;
    choice(
        ui,
        &mut sep,
        &[("lf", "LF: Linux and macOS"), ("crlf", "CRLF: Windows")],
    );
    if sep != was {
        s.line_separator = sep.to_string();
    }
    check(ui, &mut s.bom, "Start new UTF-8 files with a byte-order mark (BOM)");
    note(
        ui,
        "A project's .editorconfig (end_of_line, charset) decides instead for its files.",
    );
    ui.add_space(10.0);
    name_label(ui, "Encoding");
    ui.add(
        egui::Label::new(
            RichText::new(
                "Files are read and written as UTF-8, and a byte-order mark a file has is kept. A file in another encoding is not opened, so it cannot be damaged by saving.",
            )
            .color(theme::p().dim),
        )
        .wrap(),
    );
}

/// What a new file starts with, and whether its lines end with CRLF.
pub fn new_file_start(ide: &Ide, path: &Path) -> (String, bool) {
    let style = editorconfig::style_of(path);
    let crlf = match style.get("end_of_line") {
        Some("crlf") => true,
        Some("lf" | "cr") => false,
        _ => ide.settings.line_separator == "crlf",
    };
    let bom = match style.get("charset") {
        Some("utf-8-bom") => true,
        Some(_) => false,
        None => ide.settings.bom,
    };
    (if bom { "\u{feff}".into() } else { String::new() }, crlf)
}

// ---- Live Templates ------------------------------------------------------------

/// The ids of the languages, for writing which a template is for.
fn language_ids(ide: &Ide) -> String {
    let mut ids: Vec<&str> = ide
        .registry
        .languages
        .iter()
        .filter(|l| !l.embedded)
        .map(|l| l.id)
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids.join(", ")
}

const MINE: &str = "My templates";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Picked {
    Mine(usize),
    Plugin(usize),
}

pub fn live_templates(ui: &mut Ui, ide: &mut Ide) {
    let p = theme::p();
    let ids = language_ids(ide);
    let pick_id = Id::unique("live template picked");
    let mut picked: Option<Picked> = ui.data(|d| d.get_temp(pick_id));
    let filter_id = Id::unique("live template filter");
    let mut filter = ui.data(|d| d.get_temp::<String>(filter_id)).unwrap_or_default();
    ui.horizontal(|ui| {
        field(ui, filter_id.with("f"), &mut filter, "Find a template", 220.0);
        ui.data_mut(|d| d.insert_temp(filter_id, filter.clone()));
        if icon_button(ui, "add", "New template", false).clicked() {
            ide.settings.live_templates.push(LiveTemplate {
                group: MINE.into(),
                abbr: "new".into(),
                description: String::new(),
                text: "$END$".into(),
                languages: Vec::new(),
            });
            picked = Some(Picked::Mine(ide.settings.live_templates.len() - 1));
        }
    });
    let words = filter.trim().to_lowercase();
    let hit = |t: &LiveTemplate| {
        words.is_empty() || t.abbr.to_lowercase().contains(&words) || t.description.to_lowercase().contains(&words)
    };
    let list_height = (crate::dialogs::page_height(ui.ctx()) - 250.0).max(150.0);
    egui::ScrollArea::vertical()
        .id_salt("live templates")
        .max_height(list_height)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            let mut group = "";
            let mine: Vec<(Picked, LiveTemplate)> = ide
                .settings
                .live_templates
                .iter()
                .enumerate()
                .map(|(i, t)| (Picked::Mine(i), t.clone()))
                .collect();
            let theirs: Vec<(Picked, LiveTemplate)> = ide
                .registry
                .live_templates
                .iter()
                .enumerate()
                .map(|(i, t)| (Picked::Plugin(i), t.clone()))
                .collect();
            for (which, t) in mine.iter().chain(theirs.iter()) {
                if !hit(t) {
                    continue;
                }
                let g = if matches!(which, Picked::Mine(_)) {
                    MINE
                } else {
                    t.group.as_str()
                };
                if g != group {
                    ui.add_space(4.0);
                    ui.label(RichText::new(g).color(p.dim).font(theme::semibold(12.5)));
                    group = if matches!(which, Picked::Mine(_)) {
                        MINE
                    } else {
                        &t.group
                    };
                }
                let (r, resp) = widgets::row(ui, 26.0, picked == Some(*which), &t.abbr);
                let off = ide.settings.templates_off.contains(&t.key());
                if let Picked::Plugin(_) = which {
                    // Its check box turns it on or off.
                    let bx = egui::Rect::from_center_size(pos2(r.left() + 20.0, r.center().y), vec2(14.0, 14.0));
                    let on = !off;
                    ui.painter().rect(
                        bx,
                        3.0,
                        if on { p.accent } else { egui::Color32::TRANSPARENT },
                        Stroke::new(1.0, if on { p.accent } else { p.field_edge }),
                        egui::StrokeKind::Inside,
                    );
                    if on {
                        icons::mono(ui.painter(), "check", bx.center(), 11.0, egui::Color32::WHITE);
                    }
                    if resp.clicked() && resp.interact_pointer_pos().is_some_and(|q| bx.expand(4.0).contains(q)) {
                        let key = t.key();
                        if on {
                            ide.settings.templates_off.push(key);
                        } else {
                            ide.settings.templates_off.retain(|k| *k != key);
                        }
                        continue;
                    }
                }
                let ink = if off { p.faint } else { p.text };
                ui.painter().text(
                    pos2(r.left() + 36.0, r.center().y),
                    Align2::LEFT_CENTER,
                    &t.abbr,
                    theme::mono(13.0),
                    ink,
                );
                widgets::text(
                    ui.painter(),
                    pos2(r.left() + 150.0, r.center().y),
                    Align2::LEFT_CENTER,
                    &t.description,
                    theme::ui(12.5),
                    p.dim,
                    r.width() - 160.0,
                );
                if resp.clicked() {
                    picked = Some(*which);
                }
            }
        });
    ui.data_mut(|d| d.insert_temp(pick_id, picked));
    ui.add_space(8.0);
    let width = ui.available_width();
    match picked {
        Some(Picked::Mine(i)) if i < ide.settings.live_templates.len() => {
            let mut drop = false;
            let t = &mut ide.settings.live_templates[i];
            ui.horizontal(|ui| {
                ui.label(RichText::new("Abbreviation").color(p.text));
                let r = field(ui, Id::unique(("lt abbr", i)), &mut t.abbr, "log", 120.0);
                if r.changed() {
                    t.abbr.retain(|c| c.is_alphanumeric() || c == '_');
                }
                ui.label(RichText::new("Description").color(p.text));
                field(
                    ui,
                    Id::unique(("lt about", i)),
                    &mut t.description,
                    "What it writes",
                    260.0,
                );
                drop = icon_button(ui, "minus", "Delete this template", false).clicked();
            });
            name_label(ui, "Text");
            let rows = t.text.lines().count().clamp(3, 8);
            widgets::code_field(ui, Id::unique(("lt text", i)), &mut t.text, "print($END$)", width, rows);
            // The text as typed while the field has the focus, so a comma can be typed.
            let lid = Id::unique(("lt langs", i));
            let focused = ui.memory(|m| m.has_focus(lid));
            let mut langs = if focused {
                ui.data(|d| d.get_temp::<String>(lid.with("t")))
                    .unwrap_or_else(|| t.languages.join(", "))
            } else {
                t.languages.join(", ")
            };
            ui.horizontal(|ui| {
                ui.label(RichText::new("Languages").color(p.text));
                let r = field(ui, lid, &mut langs, "All of them", 300.0);
                if r.has_focus() {
                    ui.data_mut(|d| d.insert_temp(lid.with("t"), langs.clone()));
                } else {
                    ui.data_mut(|d| d.remove::<String>(lid.with("t")));
                }
                if r.changed() {
                    t.languages = langs
                        .split([',', ' '])
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .collect();
                }
            });
            note(
                ui,
                &format!(
                    "$NAME$ is a place to fill in, and the same name is filled in everywhere at once; $NAME:text$ shows text until then. $END$ is where the caret goes last. Tab and Shift+Tab move between places; Escape stops. Languages are written as ids: {}.",
                    ids
                ),
            );
            if drop {
                ide.settings.live_templates.remove(i);
                ui.data_mut(|d| d.insert_temp::<Option<Picked>>(pick_id, None));
            }
        }
        Some(Picked::Plugin(i)) if i < ide.registry.live_templates.len() => {
            let t = ide.registry.live_templates[i].clone();
            ui.label(
                RichText::new(format!("{}  ·  {}", t.abbr, t.description))
                    .font(theme::semibold(13.0))
                    .color(p.text),
            );
            let (r, _) = ui.allocate_exact_size(
                vec2(width, (t.text.lines().count() as f32 * 18.0 + 16.0).min(160.0)),
                Sense::hover(),
            );
            ui.painter().rect(
                r,
                6.0,
                theme::theme().editor.editor,
                Stroke::new(1.0, p.line),
                egui::StrokeKind::Inside,
            );
            let shown = t.text.replace('\t', "  ");
            ui.painter().with_clip_rect(r).text(
                pos2(r.left() + 10.0, r.top() + 8.0),
                Align2::LEFT_TOP,
                shown,
                theme::mono(12.5),
                theme::theme().editor.text,
            );
            let langs = if t.languages.is_empty() {
                "all languages".into()
            } else {
                t.languages.join(", ")
            };
            note(ui, &format!("From {} · in {langs}", t.group));
            if button(ui, "Copy to My templates", Look::Plain).clicked() {
                ide.settings.live_templates.push(LiveTemplate {
                    group: MINE.into(),
                    ..t
                });
                ui.data_mut(|d| d.insert_temp(pick_id, Some(Picked::Mine(ide.settings.live_templates.len() - 1))));
            }
        }
        _ => note(
            ui,
            "Type an abbreviation in the editor, then Tab. Your own templates come before the plugins' ones with the same abbreviation.",
        ),
    }
}

/// The files of Settings' drafts, written: `false` and the first error when one failed.
pub fn write_files(ide: &mut Ide) -> Result<(), String> {
    let drafts: Vec<(PathBuf, String)> = ide.settings_files.clone().into_iter().collect();
    for (path, text) in drafts {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        daedalus_platform::project::write_file(&path, &text)?;
        ide.settings_files.remove(&path);
    }
    ide.read_styles_again();
    Ok(())
}
