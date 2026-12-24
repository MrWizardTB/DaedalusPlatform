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
        "An assistant that answers questions about your code, writes comments and code, with models that run on this computer, or a model of OpenRouter, Anthropic or Google with your key."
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
            words: "ai assistant chat model local comment code suggestion completion qwen smollm llama download \
                    api key openrouter anthropic claude google gemini cloud",
            ui: settings_page,
        });
        to.ticks.push(tick);
        to.editor_hooks.push(EditorHook {
            keys,
            overlay: offer_popup,
        });
    }
}

/// A company's models (id, name), or why they did not come.
type ModelList = Result<Vec<(String, String)>, String>;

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
    /// The keys being typed in the settings, by company.
    key_input: std::collections::HashMap<&'static str, String>,
    /// The models a company's key can use, once loaded.
    cloud_models: std::collections::HashMap<&'static str, ModelList>,
    loading_models: Option<&'static str>,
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
    if installed(ide) || crate::assistant::quick_cloud(ide).is_some() {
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
    // Sent to the company only when the user allowed it.
    let cloud = crate::assistant::quick_cloud(ide);
    ide.ctx.request_repaint();
    ide.jobs.run(
        move || match cloud {
            Some((p, m, key)) => {
                let mut text = String::new();
                // Models that think first spend some of the length on it.
                let most = task.most().max(4000);
                crate::cloud::stream(&env, p, &key, &m, &task.messages(), most, &cancel, &mut |t| {
                    text.push_str(&t)
                })
                .and_then(|why| match why {
                    // Cut or declined: not offered as if it were whole.
                    Some(why) => Err(why),
                    None => Ok(task.clean(&text)),
                })
            }
            None => crate::client::ask(&env, &task, model, &cancel),
        },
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
    if !suggest_on(ide) || !(installed(ide) || crate::assistant::quick_cloud(ide).is_some()) {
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
             the code at the caret and offers code for a comment you write. The models below run on \
             this computer only: nothing you write leaves it. A model of another company, further \
             down, answers over the internet when you choose it.",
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
    let local = matches!(crate::assistant::engine(ide), crate::assistant::Engine::Local(_));
    let download = ide.part::<Ai>().download.clone();
    for m in &model::MODELS {
        let here = model::installed(&env, m);
        let mb = m.size / 1_000_000;
        widgets::popup_frame().fill(p.panel).inner_margin(10).show(ui, |ui| {
            ui.set_width(ui.available_width().min(560.0));
            ui.horizontal(|ui| {
                let on = local && chosen == m.id;
                if ui.radio(on, "").clicked() && !on {
                    ide.settings.plugin.insert(crate::assistant::MODEL.into(), m.id.into());
                    ide.settings
                        .plugin
                        .insert(crate::assistant::ENGINE.into(), "local".into());
                }
                ui.label(RichText::new(m.name).font(theme::semibold(13.0)).color(p.text));
                if on {
                    ui.label(small("used by the Assistant".into()));
                } else if chosen == m.id {
                    ui.label(small("used for comments and code as you type".into()));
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
    cloud_settings(ui, ide);
    ui.add_space(12.0);
    let mut on = suggest_on(ide);
    if widgets::check(ui, &mut on, "Offer code for a comment as I type").changed() {
        ide.settings.plugin.insert(SUGGEST.into(), on.to_string());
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

/// Models of other companies: a key for each, the model, and which answers.
fn cloud_settings(ui: &mut Ui, ide: &mut Ide) {
    use crate::assistant::{CLOUD_QUICK, ENGINE, Engine};
    use crate::cloud::{self, KeyFrom, PROVIDERS};
    let p = theme::p();
    let small = |t: String| RichText::new(t).color(p.dim).font(theme::ui(12.0));
    ui.label(
        RichText::new("Models of other companies")
            .font(theme::semibold(13.0))
            .color(p.text),
    );
    ui.add_space(2.0);
    ui.add(
        egui::Label::new(small(
            "With your own key, the Assistant can answer with a model of OpenRouter, Anthropic or \
             Google. The question, the code sent with it and the conversation then go to that \
             company, under its terms, and it bills your account."
                .into(),
        ))
        .wrap(),
    );
    ui.add_space(6.0);
    let env = ide.env.clone();
    let engine = crate::assistant::engine(ide);
    for pr in PROVIDERS {
        let key = cloud::key(&env, pr);
        widgets::popup_frame().fill(p.panel).inner_margin(10).show(ui, |ui| {
            ui.set_width(ui.available_width().min(560.0));
            ui.horizontal(|ui| {
                let on = matches!(&engine, Engine::Cloud(c, _) if *c == pr);
                if ui.radio(on, "").clicked() && !on {
                    ide.settings.plugin.insert(ENGINE.into(), pr.id().into());
                }
                ui.label(RichText::new(pr.name()).font(theme::semibold(13.0)).color(p.text));
                if on {
                    ui.label(small("used by the Assistant".into()));
                }
            });
            // ---- key
            match &key {
                Some((k, KeyFrom::Settings)) => {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("Key {}", cloud::masked(k))).color(p.green));
                        if widgets::button(ui, "Remove Key", widgets::Look::Plain).clicked() {
                            if let Err(e) = cloud::set_key(&env, pr, "") {
                                ide.note(Tone::Error, "The key was not removed", &e);
                            }
                            ide.part::<Ai>().cloud_models.remove(pr.id());
                        }
                    });
                }
                Some((k, KeyFrom::Variable(v))) => {
                    ui.label(RichText::new(format!("Key {} from {v}", cloud::masked(k))).color(p.green));
                }
                None => {
                    ui.horizontal(|ui| {
                        let input = ide.part::<Ai>().key_input.entry(pr.id()).or_default();
                        widgets::secret(
                            ui,
                            egui::Id::unique(("cloud key", pr.id())),
                            input,
                            &format!("{} key", pr.name()),
                            300.0,
                        );
                        let typed = input.trim().to_string();
                        ui.add_enabled_ui(!typed.is_empty(), |ui| {
                            if widgets::button(ui, "Save Key", widgets::Look::Main).clicked() {
                                match cloud::set_key(&env, pr, &typed) {
                                    Ok(()) => {
                                        ide.part::<Ai>().key_input.remove(pr.id());
                                        ide.part::<Ai>().cloud_models.remove(pr.id());
                                    }
                                    Err(e) => ide.note(Tone::Error, "The key was not saved", &e),
                                }
                            }
                        });
                    });
                    ui.horizontal(|ui| {
                        if widgets::link(ui, "Get a key").clicked() {
                            ui.ctx().open_url(egui::OpenUrl::new_tab(pr.key_page()));
                        }
                        ui.label(small(format!("or set {}", pr.variables().join(" or "))));
                    });
                }
            }
            // ---- model
            if let Some((k, _)) = &key {
                ui.add_space(4.0);
                let now = crate::assistant::cloud_model(ide, pr);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Model").color(p.dim));
                    let list = ide.part::<Ai>().cloud_models.get(pr.id()).cloned();
                    match list {
                        Some(Ok(all)) if !all.is_empty() => {
                            let items: Vec<(String, &str)> =
                                all.iter().map(|(id, name)| (format!("{name}  {id}"), "")).collect();
                            let shown = all
                                .iter()
                                .find(|(id, _)| *id == now)
                                .map_or(now.clone(), |(_, n)| n.clone());
                            let shown = if shown.is_empty() {
                                "Choose a model".to_string()
                            } else {
                                shown
                            };
                            if let Some(n) = widgets::dropdown_find(
                                ui,
                                egui::Id::unique(("cloud model", pr.id())),
                                &shown,
                                &items,
                                320.0,
                            ) && let Some((id, _)) = all.get(n)
                            {
                                ide.settings
                                    .plugin
                                    .insert(crate::assistant::cloud_model_setting(pr), id.clone());
                            }
                        }
                        _ => {
                            let mut typed = now.clone();
                            if widgets::field(
                                ui,
                                egui::Id::unique(("cloud model id", pr.id())),
                                &mut typed,
                                "Model id",
                                260.0,
                            )
                            .changed()
                            {
                                ide.settings
                                    .plugin
                                    .insert(crate::assistant::cloud_model_setting(pr), typed.trim().to_string());
                            }
                        }
                    }
                    let loading = ide.part::<Ai>().loading_models == Some(pr.id());
                    ui.add_enabled_ui(!loading, |ui| {
                        if widgets::button(
                            ui,
                            if loading { "Loading…" } else { "Load Models" },
                            widgets::Look::Plain,
                        )
                        .clicked()
                        {
                            let (env, key) = (env.clone(), k.clone());
                            ide.part::<Ai>().loading_models = Some(pr.id());
                            ide.jobs.run(
                                move || cloud::models(&env, pr, &key),
                                move |ide, r| {
                                    let ai = ide.part::<Ai>();
                                    ai.loading_models = None;
                                    ai.cloud_models.insert(pr.id(), r);
                                },
                            );
                        }
                    });
                });
                if let Some(Err(e)) = ide.part::<Ai>().cloud_models.get(pr.id()) {
                    ui.add(egui::Label::new(RichText::new(e.clone()).color(p.red)).wrap());
                }
                if pr == cloud::Provider::Anthropic && now == "claude-opus-5-6" {
                    ui.label(small(
                        "Claude Opus 5.6 is not offered to accounts with zero data retention; \
                         choose Claude Opus 5.5 there."
                            .into(),
                    ));
                }
            }
        });
        ui.add_space(6.0);
    }
    ui.label(small(format!(
        "Keys are kept in {}, readable by you only, not encrypted. They are never sent anywhere \
         but to their company.",
        env.short(&cloud::keys_file(&env))
    )));
    ui.add_space(6.0);
    let mut quick = ide.settings.plugin.get(CLOUD_QUICK).is_some_and(|v| v == "true");
    if widgets::check(
        ui,
        &mut quick,
        "Also send code to the company for Write Comment and code offered as I type",
    )
    .changed()
    {
        ide.settings.plugin.insert(CLOUD_QUICK.into(), quick.to_string());
    }
    ui.label(small(
        "Off: those stay on this computer, with a model above, even while the Assistant uses a company's model.".into(),
    ));
}
