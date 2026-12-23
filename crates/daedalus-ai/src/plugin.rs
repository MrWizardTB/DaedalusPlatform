//! Daedalus AI as a plugin: the AI Assistant window, a comment for the code at the
//! caret, and code for the comment above it, offered as you type. An edition that wants it lists the plugin;
//! the platform itself knows nothing of it. A question never holds up typing, and
//! typing on cancels it.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use daedalus_platform::env::Env;
use daedalus_platform::text::{Edit, EditKind};
use daedalus_ui::editor::Editor;
use daedalus_ui::egui::{self, Align2, Area, Id, Key, Modifiers, Order, Pos2, RichText, Ui, pos2, vec2};
use daedalus_ui::ext::{Action, EditorHook, Extensions, Plugin, SettingsPage};
use daedalus_ui::ide::{Ide, Tone};
use daedalus_ui::{icons, theme, widgets};

use crate::model::{self, Download};
use crate::task::Task;

/// How long typing must pause before code is offered for a comment.
const PAUSE: Duration = Duration::from_millis(700);
/// The setting that turns the offers as you type off.
const SUGGEST: &str = "daedalus-ai.suggest";

pub struct DaedalusAi;

impl Plugin for DaedalusAi {
    fn id(&self) -> &'static str {
        "daedalus-ai"
    }
    fn name(&self) -> &'static str {
        model::NAME
    }
    fn description(&self) -> &'static str {
        "An assistant that answers questions about your code, writes comments and code, with models that run on this computer only."
    }
    fn logo(&self) -> Option<&'static [u8]> {
        Some(include_bytes!("../logo.svg"))
    }
    fn category(&self) -> &'static str {
        "AI"
    }
    fn credits(&self) -> &'static str {
        "Daedalus AI runs Qwen2.5-Coder-1.5B-Instruct and Qwen2.5-0.5B-Instruct by Qwen (Apache-2.0) or SmolLM2-360M-Instruct by Hugging Face (Apache-2.0), with llama.cpp by the ggml authors (MIT)."
    }
    fn register(&self, to: &mut Extensions) {
        to.windows.push(Box::new(crate::assistant::Assistant));
        to.actions.push(
            Action::new("ai-assistant", "AI Assistant", "View/Tool Windows", "", |i| {
                i.toggle_window(crate::assistant::ID)
            })
            .icon("ai-assistant"),
        );
        for (n, (label, question)) in crate::assistant::QUICK.into_iter().enumerate() {
            let id = ["ai-explain", "ai-problems", "ai-tests"][n];
            to.actions.push(
                Action::new(
                    id,
                    &format!("{label} with Daedalus AI"),
                    "Code/AI Actions",
                    "",
                    move |i| {
                        if ready(i) {
                            crate::assistant::ask_about(i, question);
                        }
                    },
                )
                .icon("ai-assistant")
                .editor(),
            );
        }
        to.actions.push(
            Action::new(
                "ai-comment",
                "Write Comment with Daedalus AI",
                "Code",
                "Ctrl+Alt+Slash",
                write_comment,
            )
            .icon("ai-assistant")
            .editor(),
        );
        to.actions.push(
            Action::new(
                "ai-code",
                "Write Code for Comment with Daedalus AI",
                "Code",
                "Alt+Backslash",
                |i| suggest_code(i, true),
            )
            .icon("ai-assistant")
            .editor(),
        );
        to.settings.push(SettingsPage {
            group: "Tools",
            name: model::NAME,
            words: "ai assistant chat model local comment code suggestion completion qwen smollm llama download",
            ui: settings_page,
        });
        to.ticks.push(tick);
        to.editor_hooks.push(EditorHook {
            keys,
            overlay: offer_popup,
        });
    }
}

/// What Daedalus AI keeps in a window.
#[derive(Default)]
struct Ai {
    download: Option<Download>,
    busy: Option<Busy>,
    /// Code offered at a place of a file, until it is taken or typing goes on.
    offer: Option<Offer>,
    /// The file and version last seen, and when it changed: the pause before an offer.
    seen: Option<(PathBuf, u64)>,
    typed: Option<Instant>,
    /// Where code was last asked for, not to ask twice for the same comment.
    asked: Option<(PathBuf, usize, u64)>,
    /// Whether the model is there, and when that was looked at: another window may
    /// download or remove it.
    installed: Option<(bool, Instant)>,
}

struct Busy {
    cancel: Arc<AtomicBool>,
    /// "Writing a comment…", for the status bar.
    what: &'static str,
    /// For code offered as you type: the place it is for. Typing elsewhere ends it.
    about: Option<(PathBuf, u64, usize)>,
}

struct Offer {
    path: PathBuf,
    view: u64,
    /// Where it goes, and the file's version it was made for.
    at: usize,
    version: u64,
    code: String,
}

/// Whether a model is here for a small job (looked at every two seconds: another
/// window may download or remove one).
fn installed(ide: &mut Ide) -> bool {
    match ide.part::<Ai>().installed {
        Some((yes, at)) if at.elapsed() < Duration::from_secs(2) => yes,
        _ => {
            let yes = crate::assistant::for_quick(ide).is_some();
            ide.part::<Ai>().installed = Some((yes, Instant::now()));
            yes
        }
    }
}

fn cancel(ide: &mut Ide) {
    if let Some(b) = ide.part::<Ai>().busy.take() {
        b.cancel.store(true, Ordering::Relaxed);
    }
}

/// The comment's signs of the language at the caret: a line comment, or a block one.
fn comment_signs(ed: &Editor) -> Option<(String, String)> {
    let lang = ed
        .language_at(ed.carets.primary().head)
        .or_else(|| ed.language.clone())?;
    if let Some(l) = lang.line_comment {
        return Some((l.to_string(), String::new()));
    }
    lang.block_comment.map(|(a, b)| (a.to_string(), b.to_string()))
}

fn language_name(ed: &Editor) -> String {
    ed.language_at(ed.carets.primary().head)
        .or_else(|| ed.language.clone())
        .map_or_else(|| "plain text".to_string(), |l| l.name.to_string())
}

/// The code a comment is for: the selection, or the block that starts on the caret's
/// line (until the indentation comes back to where it began), at most 40 lines.
fn code_at(ed: &Editor) -> (usize, String) {
    let c = ed.carets.primary();
    if c.has_selection() {
        let r = c.range();
        let (line, _) = ed.buffer.line_col(r.start);
        return (line, ed.buffer.slice(r));
    }
    let (first, _) = ed.buffer.line_col(c.head);
    let indent = |t: &str| t.len() - t.trim_start().len();
    let start = ed.buffer.line_text(first);
    let base = indent(&start);
    let mut lines = vec![start];
    for line in first + 1..ed.buffer.len_lines().min(first + 40) {
        let t = ed.buffer.line_text(line);
        if !t.trim().is_empty() && indent(&t) <= base {
            // The block's closing line ("}", "end") belongs to it.
            if t.trim().len() <= 3 {
                lines.push(t);
            }
            break;
        }
        lines.push(t);
    }
    (first, lines.join("\n"))
}

fn indent_of(text: &str) -> String {
    text.chars().take_while(|c| *c == ' ' || *c == '\t').collect()
}

/// Writes a comment above the code at the caret.
fn write_comment(ide: &mut Ide) {
    if !ready(ide) {
        return;
    }
    let Some(ed) = ide.editor() else { return };
    let Some((open, close)) = comment_signs(ed) else {
        ide.note(
            Tone::Info,
            "No comments in this file",
            "Its language has no comment signs.",
        );
        return;
    };
    let (line, code) = code_at(ed);
    if code.trim().is_empty() {
        ide.note(
            Tone::Info,
            "Nothing to describe",
            "Put the caret on the code, or select it.",
        );
        return;
    }
    let path = ed.path.clone();
    let version = ed.buffer.version();
    let at = ed.buffer.pos(line, 0);
    let task = Task::Comment {
        language: language_name(ed),
        code,
    };
    ask(ide, task, "Writing a comment…", None, move |ide, sentence| {
        if sentence.is_empty() {
            ide.note(Tone::Info, "Daedalus AI had nothing to say", "Try selecting the code.");
            return;
        }
        let syntaxes = ide.syntaxes.clone();
        let Some(ed) = ide.editor_of(&path) else { return };
        // Where the line is now, after what was typed meanwhile.
        let Some(at) = ed.buffer.follow(version, at) else {
            return;
        };
        let (line, _) = ed.buffer.line_col(at);
        let start = ed.buffer.pos(line, 0);
        let indent = indent_of(&ed.buffer.line_text(line));
        let comment = if close.is_empty() {
            format!("{indent}{open} {sentence}\n")
        } else {
            format!("{indent}{open} {sentence} {close}\n")
        };
        // One step of Undo takes it away.
        ed.edit(&syntaxes, |b, c, _| {
            b.break_undo();
            b.apply(vec![Edit::new(start..start, comment)], c, EditKind::Other);
            b.break_undo();
        });
    });
}

/// The comment lines just above the caret's empty line, if there are any.
fn comment_above(ed: &Editor) -> Option<(usize, String)> {
    let (open, _) = comment_signs(ed)?;
    let head = ed.carets.primary();
    if head.has_selection() || ed.carets.count() > 1 {
        return None;
    }
    let (line, _) = ed.buffer.line_col(head.head);
    if line == 0 || !ed.buffer.line_text(line).trim().is_empty() {
        return None;
    }
    let mut lines = Vec::new();
    let mut l = line;
    while l > 0 && lines.len() < 6 {
        l -= 1;
        let t = ed.buffer.line_text(l);
        if !t.trim_start().starts_with(open.as_str()) {
            break;
        }
        lines.insert(0, t.trim().to_string());
    }
    (!lines.is_empty()).then(|| (line, lines.join("\n")))
}

/// Offers code for the comment above the caret. `asked`: the user asked (a shortcut),
/// so being unable says why; as you type it stays quiet.
fn suggest_code(ide: &mut Ide, asked: bool) {
    if asked && !ready(ide) {
        return;
    }
    let Some(ed) = ide.editor() else { return };
    let Some((line, comment)) = comment_above(ed) else {
        if asked {
            ide.note(
                Tone::Info,
                "Write a comment first",
                "On an empty line under a comment, Daedalus AI writes the code it describes.",
            );
        }
        return;
    };
    let (path, view, version, at) = (ed.path.clone(), ed.view, ed.buffer.version(), ed.carets.primary().head);
    let task = Task::Code {
        language: language_name(ed),
        comment,
    };
    ide.part::<Ai>().asked = Some((path.clone(), line, version));
    let about = (!asked).then(|| (path.clone(), version, at));
    ask(ide, task, "Writing code…", about, move |ide, code| {
        let still = ide
            .editor_of(&path)
            .is_some_and(|e| e.buffer.version() == version && e.carets.primary().head == at);
        if still && !code.trim().is_empty() {
            ide.part::<Ai>().offer = Some(Offer {
                path,
                view,
                at,
                version,
                code,
            });
        }
    });
}

/// Whether the model can answer; if not, opens its settings, which say how to get it.
fn ready(ide: &mut Ide) -> bool {
    if installed(ide) {
        return true;
    }
    ide.dialogs
        .push(Box::new(daedalus_ui::dialogs::Settings::page(model::NAME)));
    false
}

/// Asks in the background. `about`: an offer as you type, for this place; it is quiet
/// when it fails, and typing elsewhere cancels it.
fn ask(
    ide: &mut Ide,
    task: Task,
    what: &'static str,
    about: Option<(PathBuf, u64, usize)>,
    then: impl FnOnce(&mut Ide, String) + 'static + Send,
) {
    cancel(ide);
    let cancel = Arc::new(AtomicBool::new(false));
    let quiet = about.is_some();
    ide.part::<Ai>().busy = Some(Busy {
        cancel: cancel.clone(),
        what,
        about,
    });
    let env = ide.env.clone();
    let mine = cancel.clone();
    let model = crate::assistant::for_quick(ide).map_or(model::MODELS[0].id, |m| m.id);
    ide.ctx.request_repaint();
    ide.jobs.run(
        move || crate::client::ask(&env, &task, model, &cancel),
        move |ide, answer| {
            let ai = ide.part::<Ai>();
            if ai.busy.as_ref().is_some_and(|b| Arc::ptr_eq(&b.cancel, &mine)) {
                ai.busy = None;
            }
            match answer {
                Ok(text) => then(ide, text),
                Err(e) if e == crate::client::CANCELLED || quiet => {}
                Err(e) => ide.note(Tone::Error, "Daedalus AI did not answer", &e),
            }
        },
    );
}

fn suggest_on(ide: &Ide) -> bool {
    ide.settings.plugin.get(SUGGEST).is_none_or(|v| v != "false")
}

/// Every frame: the download, what typing changed, and code offered once typing pauses
/// under a comment.
fn tick(ide: &mut Ide) {
    crate::assistant::poll(ide);
    let ctx = ide.ctx.clone();
    if let Some(d) = ide.part::<Ai>().download.clone() {
        ctx.request_repaint_after(Duration::from_millis(250));
        if let Some(r) = d.ended() {
            let ai = ide.part::<Ai>();
            ai.download = None;
            ai.installed = None;
            match r {
                Ok(()) => ide.note(
                    Tone::Info,
                    &format!("{} is ready", d.model.name),
                    "It runs on this computer only.",
                ),
                Err(e) => ide.note(Tone::Error, &format!("{} was not downloaded", d.model.name), &e),
            }
        }
    }
    let now = ide
        .editor()
        .map(|e| (e.path.clone(), e.buffer.version(), e.carets.primary().head));
    let ai = ide.part::<Ai>();
    // An edit: the pause starts again, and what was asked for another place ends.
    let here = now.as_ref().map(|(p, v, _)| (p.clone(), *v));
    if here != ai.seen {
        if ai.seen.is_some() {
            ai.typed = Some(Instant::now());
        }
        ai.seen = here;
    }
    if let Some(b) = &ai.busy
        && let Some(about) = &b.about
        && now.as_ref() != Some(about)
    {
        b.cancel.store(true, Ordering::Relaxed);
        ai.busy = None;
    }
    // An offer lasts while nothing changes where it was made.
    if let Some(o) = &ai.offer
        && now
            .as_ref()
            .is_none_or(|(p, v, at)| *p != o.path || *v != o.version || *at != o.at)
    {
        ai.offer = None;
    }
    if ai.busy.is_some() || ai.offer.is_some() {
        return;
    }
    // The Assistant's answer comes first: an offer would wait behind it.
    if ide.part::<crate::assistant::Chat>().busy() {
        return;
    }
    let ai = ide.part::<Ai>();
    let Some(typed) = ai.typed else { return };
    if typed.elapsed() < PAUSE {
        ctx.request_repaint_after(PAUSE - typed.elapsed());
        return;
    }
    ai.typed = None;
    if !suggest_on(ide) || !installed(ide) {
        return;
    }
    let Some(ed) = ide.editor() else { return };
    let Some((line, _)) = comment_above(ed) else { return };
    let here = (ed.path.clone(), line, ed.buffer.version());
    if ide.part::<Ai>().asked.as_ref() != Some(&here) {
        suggest_code(ide, false);
    }
}

/// Before the editor reads the keys: Tab takes the code offered here, Escape drops it.
fn keys(ui: &mut Ui, ed: &mut Editor, ide: &mut Ide) {
    let ai = ide.part::<Ai>();
    let Some(o) = &ai.offer else { return };
    if o.path != ed.path || o.view != ed.view {
        return;
    }
    // Completion has the keys while it is open.
    if ed.completing.is_some() {
        ai.offer = None;
        return;
    }
    if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
        ai.offer = None;
        return;
    }
    if !ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Tab)) {
        return;
    }
    let Some(o) = ai.offer.take() else { return };
    // Every line under the first gets the caret line's indentation.
    let (line, _) = ed.buffer.line_col(o.at);
    let indent = indent_of(&ed.buffer.line_text(line));
    let code = o.code.replace('\n', &format!("\n{indent}"));
    let syntaxes = ide.syntaxes.clone();
    ed.edit(&syntaxes, |b, c, _| {
        b.break_undo();
        b.apply(vec![Edit::new(o.at..o.at, code)], c, EditKind::Other);
        b.break_undo();
    });
}

/// The code offered, under the caret, where completion shows; and while Daedalus AI
/// writes, a small sign at the caret.
fn offer_popup(ui: &Ui, ed: &Editor, ide: &mut Ide, caret: Pos2, row: f32) {
    let p = theme::p();
    let ai = ide.part::<Ai>();
    let at = pos2(caret.x, caret.y + row + 4.0);
    if let Some(b) = &ai.busy {
        Area::new(Id::unique(("ai busy", &ed.path, ed.view)))
            .order(Order::Foreground)
            .pivot(Align2::LEFT_TOP)
            .fixed_pos(at)
            .show(ui.ctx(), |ui| {
                widgets::popup_frame()
                    .inner_margin(egui::Margin::symmetric(8, 4))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().size(12.0).color(p.dim));
                            ui.label(RichText::new(b.what).font(theme::ui(12.0)).color(p.dim));
                        });
                    });
            });
        return;
    }
    let Some(o) = &ai.offer else { return };
    if o.path != ed.path || o.view != ed.view {
        return;
    }
    Area::new(Id::unique(("ai offer", &ed.path, ed.view)))
        .order(Order::Foreground)
        .pivot(Align2::LEFT_TOP)
        .fixed_pos(at)
        .constrain(true)
        .show(ui.ctx(), |ui| {
            widgets::popup_frame().inner_margin(10).show(ui, |ui| {
                ui.set_max_width(560.0);
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), egui::Sense::hover());
                    icons::color(ui.painter(), "ai-assistant", r.center(), 14.0, p.accent);
                    ui.label(RichText::new(model::NAME).font(theme::semibold(12.0)).color(p.dim));
                });
                ui.add_space(4.0);
                let mut job = egui::text::LayoutJob::default();
                theme::append_code(
                    &mut job,
                    &o.code,
                    egui::TextFormat::simple(theme::mono(12.5), p.text),
                    false,
                );
                ui.label(job);
                ui.add_space(6.0);
                ui.label(
                    RichText::new("Tab inserts, Esc dismisses. Read it before you keep it.")
                        .font(theme::ui(11.5))
                        .color(p.faint),
                );
            });
        });
}

/// Settings › Tools › Daedalus AI: the models, each downloaded, taken from a file or
/// removed, and the one the Assistant uses.
fn settings_page(ui: &mut Ui, ide: &mut Ide) {
    let p = theme::p();
    let env: Env = ide.env.clone();
    ui.add(
        egui::Label::new(
            "Daedalus AI answers questions in the AI Assistant window, writes a one-line comment for \
             the code at the caret and offers code for a comment you write. Its models run on this \
             computer only: nothing you write leaves it.",
        )
        .wrap(),
    );
    ui.add_space(4.0);
    let small = |t: String| RichText::new(t).color(p.dim).font(theme::ui(12.0));
    if crate::client::server_program(&env).is_none() {
        ui.label(
            RichText::new(
                "llama.cpp's server is missing: it comes with the IDE's package, or put llama-server on the PATH.",
            )
            .color(p.red),
        );
    }
    ui.add_space(8.0);
    ui.label(RichText::new("Models").font(theme::semibold(13.0)).color(p.text));
    ui.add_space(4.0);
    let chosen = crate::assistant::chosen(ide).id;
    let download = ide.part::<Ai>().download.clone();
    for m in &model::MODELS {
        let here = model::installed(&env, m);
        let mb = m.size / 1_000_000;
        widgets::popup_frame().fill(p.panel).inner_margin(10).show(ui, |ui| {
            ui.set_width(ui.available_width().min(560.0));
            ui.horizontal(|ui| {
                let mut on = chosen == m.id;
                if ui.radio(on, "").clicked() && !on {
                    on = true;
                    ide.settings.plugin.insert(crate::assistant::MODEL.into(), m.id.into());
                    ide.save_settings();
                }
                ui.label(RichText::new(m.name).font(theme::semibold(13.0)).color(p.text));
                if on {
                    ui.label(small("used by the Assistant".into()));
                }
            });
            ui.label(small(format!("{} · {}. {mb} MB.", m.by, m.license)));
            ui.label(RichText::new(m.good_at).color(p.dim));
            ui.add_space(4.0);
            ui.horizontal(|ui| match &download {
                Some(d) if std::ptr::eq(d.model, m) => {
                    let done = d.done.load(Ordering::Relaxed) / 1_000_000;
                    let (r, _) = ui.allocate_exact_size(vec2(200.0, 4.0), egui::Sense::hover());
                    ui.painter().rect_filled(r, 2.0, p.line);
                    let mut full = r;
                    full.set_width((r.width() * d.part()).max(4.0));
                    ui.painter().rect_filled(full, 2.0, p.accent);
                    ui.label(small(format!("{done} of {mb} MB")));
                    if widgets::button(ui, "Stop", widgets::Look::Plain).clicked() {
                        d.cancel();
                    }
                }
                _ if here => {
                    ui.label(RichText::new("On this computer").color(p.green));
                    if widgets::button(ui, "Remove", widgets::Look::Plain).clicked() {
                        match model::remove(&env, m) {
                            Ok(()) => ide.part::<Ai>().installed = None,
                            Err(e) => ide.note(Tone::Error, "The model was not removed", &e),
                        }
                    }
                }
                _ => {
                    ui.add_enabled_ui(download.is_none(), |ui| {
                        if widgets::button(ui, "Download", widgets::Look::Main).clicked() {
                            match Download::start(&env, m) {
                                Ok(d) => ide.part::<Ai>().download = Some(d),
                                Err(e) => ide.note(Tone::Info, "Not now", &e),
                            }
                        }
                        if widgets::button(ui, "Use a File on This Computer…", widgets::Look::Plain).clicked() {
                            choose_file(ide, m);
                        }
                    });
                }
            });
        });
        ui.add_space(6.0);
    }
    ui.label(small(format!(
        "Kept in {}. The model in use stays in memory (the 1.5B model about 1.7 GB, the others under \
         700 MB) and is given back after five idle minutes.",
        env.short(&model::root(&env))
    )));
    ui.add_space(12.0);
    let mut on = suggest_on(ide);
    if widgets::check(ui, &mut on, "Offer code for a comment as I type").changed() {
        ide.settings.plugin.insert(SUGGEST.into(), on.to_string());
        ide.save_settings();
    }
    ui.add_space(4.0);
    ui.label(small(
        "Write Comment: Ctrl+Alt+/. Write Code for the comment above the caret: Alt+\\. Read what it \
         writes before you keep it."
            .into(),
    ));
}

/// Takes the model from a .gguf file already on the computer, when it is the same.
fn choose_file(ide: &mut Ide, m: &'static model::Model) {
    let from = std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from);
    let dialog = daedalus_ui::dialogs::Folder::file("Use a Model File", "Use", &from, ".gguf", move |ide, path| {
        let (env, path) = (ide.env.clone(), PathBuf::from(path));
        ide.note(
            Tone::Info,
            &format!("Checking {}…", m.name),
            "It reads the whole file once.",
        );
        ide.jobs.run(
            move || model::take_from(&env, m, &path),
            move |ide, r| {
                ide.part::<Ai>().installed = None;
                match r {
                    Ok(()) => ide.note(
                        Tone::Info,
                        &format!("{} is ready", m.name),
                        "It runs on this computer only.",
                    ),
                    Err(e) => ide.note(Tone::Error, "That file was not used", &e),
                }
            },
        );
    });
    ide.dialogs.push(Box::new(dialog));
}
