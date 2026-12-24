//! The AI Assistant window: questions about the code, answered word by word by a model
//! on this computer, or by one of OpenRouter, Anthropic or Google with the user's key. The conversation is kept while the window is open and
//! goes with New Chat or when the IDE closes; nothing of it is written to disk.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use daedalus_platform::syntax::Token;
use daedalus_platform::text::{Buffer, Edit, EditKind};
use daedalus_ui::egui::text::{LayoutJob, TextFormat};
use daedalus_ui::egui::{self, Align, Frame, Id, Key, Layout, Margin, Modifiers, RichText, ScrollArea, Ui, vec2};
use daedalus_ui::ext::{Side, ToolWindow};
use daedalus_ui::ide::{Ide, Tone};
use daedalus_ui::{icons, markdown, theme, widgets};

use crate::cloud::{self, Provider};
use crate::helper::Question;
use crate::model::{self, Model};
use crate::server::Message;

pub const ID: &str = "ai-assistant";
/// The setting with the model the Assistant uses.
pub const MODEL: &str = "daedalus-ai.model";
/// Where the Assistant's answers come from: "local", or a company's id.
pub const ENGINE: &str = "daedalus-ai.engine";
/// Code offered as you type and Write Comment may go to the company too.
pub const CLOUD_QUICK: &str = "daedalus-ai.cloud-quick";
/// The whole conversation sent at most to a company's model, in characters.
const MOST_SENT_CLOUD: usize = 200_000;
/// The longest answer, in tokens.
const MOST: usize = 1024;
/// The code sent along with a question at most, in characters (about 1,500 tokens).
const MOST_CODE: usize = 6000;
/// The whole conversation sent at most, in characters: with the answer it stays in the
/// model's context of 4,096 tokens.
const MOST_SENT: usize = 10_000;
/// Lines around the caret sent when nothing is selected.
const AROUND: usize = 30;

const SYSTEM: &str = "You are Daedalus AI, the coding assistant of the Daedalus IDE, helping a developer \
with their code. Answer briefly and exactly. Put code in fenced blocks that name the language. \
When you are not sure, say so.";

/// What answers the Assistant.
#[derive(Clone)]
pub enum Engine {
    Local(&'static Model),
    Cloud(Provider, String),
}

impl Engine {
    /// "Qwen2.5-Coder-1.5B-Instruct", "claude-opus-5-6 · Anthropic".
    pub fn label(&self) -> String {
        match self {
            Self::Local(m) => m.name.into(),
            Self::Cloud(p, m) if m.is_empty() => format!("{} (no model chosen)", p.name()),
            Self::Cloud(p, m) => format!("{m} · {}", p.name()),
        }
    }
}

/// The setting with the model of a company.
pub fn cloud_model_setting(p: Provider) -> String {
    format!("daedalus-ai.{}.model", p.id())
}

/// The model of a company the user chose, or the first one it offers.
pub fn cloud_model(ide: &Ide, p: Provider) -> String {
    ide.settings
        .plugin
        .get(&cloud_model_setting(p))
        .cloned()
        .unwrap_or_else(|| p.first_model().to_string())
}

pub fn engine(ide: &Ide) -> Engine {
    match ide.settings.plugin.get(ENGINE).and_then(|e| Provider::by_id(e)) {
        Some(p) => Engine::Cloud(p, cloud_model(ide, p)),
        None => Engine::Local(chosen(ide)),
    }
}

/// Ready to answer: the model is here, or the company has a key and a model.
pub fn ready(ide: &Ide) -> bool {
    match engine(ide) {
        Engine::Local(m) => model::installed(&ide.env, m),
        Engine::Cloud(p, m) => !m.is_empty() && cloud::key(&ide.env, p).is_some(),
    }
}

/// The company small jobs go to, when the user allowed it.
pub fn quick_cloud(ide: &Ide) -> Option<(Provider, String, String)> {
    if ide.settings.plugin.get(CLOUD_QUICK).is_none_or(|v| v != "true") {
        return None;
    }
    let Engine::Cloud(p, m) = engine(ide) else { return None };
    let (key, _) = cloud::key(&ide.env, p)?;
    (!m.is_empty()).then_some((p, m, key))
}

/// The local model chosen in the settings, or the first.
pub fn chosen(ide: &Ide) -> &'static Model {
    ide.settings
        .plugin
        .get(MODEL)
        .and_then(|id| model::by_id(id))
        .unwrap_or(&model::MODELS[0])
}

/// The model a small job (a comment) uses: the chosen one when it is here, otherwise
/// any that is.
pub fn for_quick(ide: &Ide) -> Option<&'static Model> {
    let m = chosen(ide);
    if model::installed(&ide.env, m) {
        return Some(m);
    }
    model::installed_models(&ide.env).into_iter().next()
}

/// The conversation of a window.
#[derive(Default)]
pub struct Chat {
    turns: Vec<Turn>,
    input: String,
    live: Option<Live>,
    /// The code at the caret is not sent along.
    leave_out: bool,
    focus: bool,
    /// Code blocks already coloured, by their language and text.
    coloured: HashMap<u64, LayoutJob>,
}

impl Chat {
    pub fn busy(&self) -> bool {
        self.live.is_some()
    }
}

struct Turn {
    user: bool,
    /// What the window shows.
    text: String,
    /// What the model read, with the code sent along; the same every time it is sent
    /// again, so the server reads only what is new.
    sent: String,
    /// "main.ts, lines 12–40".
    about: Option<String>,
    model: Option<String>,
    /// Why the answer may be slow.
    warning: Option<String>,
    /// Ended by Stop, or by an error (said here).
    stopped: bool,
    error: Option<String>,
    /// Why it ended early (cut at its longest, declined).
    note: Option<String>,
}

struct Live {
    cancel: Arc<AtomicBool>,
    shared: Arc<Mutex<Stream>>,
}

#[derive(Default)]
struct Stream {
    text: String,
    loading: Option<String>,
    warning: Option<String>,
    note: Option<String>,
    ended: Option<Result<(), String>>,
}

pub struct Assistant;

impl ToolWindow for Assistant {
    fn id(&self) -> &'static str {
        ID
    }
    fn title(&self) -> &'static str {
        "AI Assistant"
    }
    fn icon(&self) -> &'static str {
        "ai-assistant"
    }
    fn side(&self) -> Side {
        Side::Right
    }
    fn header(&mut self, ui: &mut Ui, ide: &mut Ide) {
        let empty = ide.part::<Chat>().turns.is_empty();
        ui.add_enabled_ui(!empty, |ui| {
            if widgets::icon_button(ui, "add", "New Chat", false).clicked() {
                new_chat(ide);
            }
        });
    }
    fn ui(&mut self, ui: &mut Ui, ide: &mut Ide) {
        poll(ide);
        Frame::new().inner_margin(Margin::symmetric(10, 0)).show(ui, |ui| {
            ui.set_min_height(ui.available_height());
            show(ui, ide);
        });
    }
}

/// Every frame, also while the window is hidden: the answer coming in.
pub fn poll(ide: &mut Ide) {
    let chat = ide.part::<Chat>();
    let Some(live) = &chat.live else { return };
    let Ok(mut s) = live.shared.lock() else { return };
    let text = std::mem::take(&mut s.text);
    let ended = s.ended.take();
    let warning = s.warning.take();
    let note = s.note.take();
    drop(s);
    if let Some(t) = chat.turns.last_mut()
        && !t.user
    {
        t.text.push_str(&text);
        t.sent.push_str(&text);
        if warning.is_some() {
            t.warning = warning;
        }
        if note.is_some() {
            t.note = note;
        }
    }
    let Some(r) = ended else { return };
    chat.live = None;
    if let Some(t) = chat.turns.last_mut() {
        match r {
            Ok(()) => {}
            Err(e) if e == crate::client::CANCELLED => t.stopped = true,
            Err(e) => {
                t.stopped = true;
                t.error = Some(e);
            }
        }
        // An answer that is only the start of one is not read again.
        let half = t.stopped;
        t.sent = t.sent.trim().to_string();
        if half && t.sent.is_empty() {
            t.sent = "(no answer)".into();
        }
    }
}

fn new_chat(ide: &mut Ide) {
    stop(ide);
    let chat = ide.part::<Chat>();
    chat.turns.clear();
    chat.coloured.clear();
    chat.focus = true;
}

fn stop(ide: &mut Ide) {
    if let Some(l) = &ide.part::<Chat>().live {
        l.cancel.store(true, Ordering::Relaxed);
    }
}

/// Asks a question from outside the window (Explain Code and the others): it opens,
/// and the question goes with the code at the caret.
pub fn ask_about(ide: &mut Ide, question: &str) {
    ide.show_window(ID);
    if ide.part::<Chat>().busy() {
        ide.note(
            Tone::Info,
            "Daedalus AI is answering",
            "Stop it, or wait for the answer.",
        );
        return;
    }
    if !ready(ide) {
        return;
    }
    ide.part::<Chat>().leave_out = false;
    send(ide, question.to_string());
}

/// The code a question is about: the selection, or the lines around the caret.
fn code_at(ide: &Ide) -> Option<(String, String)> {
    let ed = ide.editor()?;
    let c = ed.carets.primary();
    let (first, last, what) = if c.has_selection() {
        let r = c.range();
        let (a, _) = ed.buffer.line_col(r.start);
        let (b, col) = ed.buffer.line_col(r.end);
        // A selection that ends at the start of a line leaves that line out.
        let b = if col == 0 && b > a { b - 1 } else { b };
        (a, b, "selected")
    } else {
        let (l, _) = ed.buffer.line_col(c.head);
        let last = ed.buffer.len_lines().saturating_sub(1);
        (l.saturating_sub(AROUND), (l + AROUND).min(last), "around the caret")
    };
    let mut code = String::new();
    let mut end = first;
    for line in first..=last {
        let t = ed.buffer.line_text(line);
        if code.len() + t.len() + 1 > MOST_CODE {
            break;
        }
        code.push_str(&t);
        code.push('\n');
        end = line;
    }
    if code.trim().is_empty() {
        return None;
    }
    let name = ide
        .project
        .as_ref()
        .and_then(|p| ed.path.strip_prefix(&p.root).ok())
        .unwrap_or(&ed.path)
        .display()
        .to_string();
    let lang = ed.language.as_ref().map_or("", |l| l.name);
    let fence = ed.language.as_ref().map_or("", |l| l.id);
    let about = if first == end {
        format!("{name}, line {}", first + 1)
    } else {
        format!("{name}, lines {}–{}", first + 1, end + 1)
    };
    let sent = format!(
        "The code {what} in {name}{}, lines {}–{}:\n```{fence}\n{code}```",
        if lang.is_empty() {
            String::new()
        } else {
            format!(" ({lang})")
        },
        first + 1,
        end + 1
    );
    Some((about, sent))
}

fn send(ide: &mut Ide, question: String) {
    let question = question.trim().to_string();
    if question.is_empty() {
        return;
    }
    let engine = engine(ide);
    let key = match &engine {
        Engine::Cloud(p, _) => cloud::key(&ide.env, *p).map(|(k, _)| k),
        Engine::Local(_) => None,
    };
    let attached = if ide.part::<Chat>().leave_out {
        None
    } else {
        code_at(ide)
    };
    let (about, sent) = match attached {
        Some((about, code)) => (Some(about), format!("{question}\n\n{code}")),
        None => (None, question.clone()),
    };
    let chat = ide.part::<Chat>();
    chat.turns.push(Turn {
        user: true,
        text: question,
        sent,
        about,
        model: None,
        warning: None,
        stopped: false,
        error: None,
        note: None,
    });
    chat.turns.push(Turn {
        user: false,
        text: String::new(),
        sent: String::new(),
        about: None,
        model: Some(engine.label()),
        warning: None,
        stopped: false,
        error: None,
        note: None,
    });
    let limit = match engine {
        Engine::Local(_) => MOST_SENT,
        Engine::Cloud(..) => MOST_SENT_CLOUD,
    };
    let messages = conversation(&chat.turns[..chat.turns.len() - 1], limit);
    let cancel = Arc::new(AtomicBool::new(false));
    let shared = Arc::new(Mutex::new(Stream::default()));
    chat.live = Some(Live {
        cancel: cancel.clone(),
        shared: shared.clone(),
    });
    let (env, ctx) = (ide.env.clone(), ide.ctx.clone());
    if let Engine::Cloud(p, m) = engine {
        std::thread::spawn(move || {
            let r = match key {
                Some(key) => cloud::stream(&env, p, &key, &m, &messages, cloud::MOST, &cancel, &mut |piece| {
                    if let Ok(mut s) = shared.lock() {
                        s.text.push_str(&piece);
                    }
                    ctx.request_repaint();
                }),
                None => Err(format!("No key for {}: add one in the settings.", p.name())),
            };
            if let Ok(mut s) = shared.lock() {
                s.ended = Some(r.map(|why| {
                    s.note = why;
                }));
            }
            ctx.request_repaint();
        });
        return;
    }
    let Engine::Local(m) = engine else { return };
    let q = Question {
        model: m.id.into(),
        messages,
        most: MOST,
        quick: false,
    };
    std::thread::spawn(move || {
        let r = crate::client::stream(&env, &q, &cancel, &mut |reply| {
            if let Ok(mut s) = shared.lock() {
                if let Some(p) = reply.piece {
                    s.text.push_str(&p);
                    s.loading = None;
                }
                if let Some(l) = reply.loading {
                    s.loading = Some(l);
                }
                if let Some(w) = reply.warning {
                    s.warning = Some(w);
                }
            }
            ctx.request_repaint();
        });
        if let Ok(mut s) = shared.lock() {
            s.ended = Some(r);
        }
        ctx.request_repaint();
    });
}

/// What the model reads: what it is, then the conversation, the oldest turns left out
/// when it is too long.
fn conversation(turns: &[Turn], most: usize) -> Vec<Message> {
    let mut from = 0;
    let size = |ts: &[Turn]| ts.iter().map(|t| t.sent.len()).sum::<usize>();
    // Whole questions with their answers go, never the last question.
    while size(&turns[from..]) > most && turns.len() - from > 1 {
        from += 2.min(turns.len() - from - 1);
    }
    let mut out = vec![Message::new("system", SYSTEM)];
    for t in &turns[from..] {
        out.push(Message::new(if t.user { "user" } else { "assistant" }, t.sent.clone()));
    }
    out
}

fn show(ui: &mut Ui, ide: &mut Ide) {
    let p = theme::p();
    match engine(ide) {
        Engine::Local(m) if !model::installed(&ide.env, m) => {
            no_model(ui, ide, m);
            return;
        }
        Engine::Cloud(p, m) if m.is_empty() || cloud::key(&ide.env, p).is_none() => {
            no_key(ui, ide, p, m.is_empty());
            return;
        }
        _ => {}
    }
    let input_height = 146.0;
    let list = (ui.available_height() - input_height).max(80.0);
    let empty = ide.part::<Chat>().turns.is_empty();
    ui.allocate_ui(vec2(ui.available_width(), list), |ui| {
        ui.set_min_size(vec2(ui.available_width(), list));
        if empty {
            welcome(ui, ide);
            return;
        }
        ScrollArea::vertical()
            .id_salt("ai chat")
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                ui.add_space(8.0);
                turns(ui, ide);
                ui.add_space(8.0);
            });
    });
    ui.painter().hline(
        ui.max_rect().x_range(),
        ui.cursor().top(),
        egui::Stroke::new(1.0, p.line),
    );
    ask_box(ui, ide);
}

/// A company was chosen, but it has no key, or no model is chosen.
fn no_key(ui: &mut Ui, ide: &mut Ide, p: Provider, no_model: bool) {
    let pal = theme::p();
    ui.add_space(24.0);
    ui.vertical_centered(|ui| {
        ui.set_max_width(300.0);
        let (r, _) = ui.allocate_exact_size(vec2(32.0, 32.0), egui::Sense::hover());
        icons::color(ui.painter(), "ai-assistant", r.center(), 28.0, pal.faint);
        ui.add_space(8.0);
        let (title, body) = if cloud::key(&ide.env, p).is_none() {
            (
                format!("Add your {} key", p.name()),
                format!(
                    "The Assistant answers with a model of {} when it has your key. Add it in the                      settings, or set {}.",
                    p.name(),
                    p.variables().join(" or ")
                ),
            )
        } else {
            debug_assert!(no_model);
            (
                format!("Choose a model of {}", p.name()),
                "Choose one of the models your key can use in the settings.".to_string(),
            )
        };
        ui.label(RichText::new(title).font(theme::semibold(13.0)).color(pal.text));
        ui.add_space(4.0);
        ui.add(egui::Label::new(RichText::new(body).color(pal.dim)).wrap());
        ui.add_space(10.0);
        if widgets::button(ui, "Open Daedalus AI Settings", widgets::Look::Main).clicked() {
            ide.dialogs
                .push(Box::new(daedalus_ui::dialogs::Settings::page(model::NAME)));
        }
        if widgets::button(ui, "Use a Model on This Computer", widgets::Look::Plain).clicked() {
            ide.settings.plugin.insert(ENGINE.into(), "local".into());
            ide.save_settings();
        }
    });
}

fn no_model(ui: &mut Ui, ide: &mut Ide, m: &'static Model) {
    let p = theme::p();
    // Another model may be here already (the one of 1.0.2, for one).
    let other = model::installed_models(&ide.env).into_iter().next();
    ui.add_space(24.0);
    ui.vertical_centered(|ui| {
        ui.set_max_width(300.0);
        let (r, _) = ui.allocate_exact_size(vec2(32.0, 32.0), egui::Sense::hover());
        icons::color(ui.painter(), "ai-assistant", r.center(), 28.0, p.faint);
        ui.add_space(8.0);
        ui.label(
            RichText::new(format!("{} is not on this computer", m.name))
                .font(theme::semibold(13.0))
                .color(p.text),
        );
        ui.add_space(4.0);
        ui.add(
            egui::Label::new(
                RichText::new(format!(
                    "The Assistant answers with {}, which runs here and nowhere else. Download it \
                     once ({} MB) in the settings, or use the same file if you have it already.",
                    m.name,
                    m.size / 1_000_000
                ))
                .color(p.dim),
            )
            .wrap(),
        );
        ui.add_space(10.0);
        if widgets::button(ui, "Open Daedalus AI Settings", widgets::Look::Main).clicked() {
            ide.dialogs
                .push(Box::new(daedalus_ui::dialogs::Settings::page(model::NAME)));
        }
        // Another model here answers too, if less well: offered, not urged.
        if let Some(o) = other
            && widgets::button(ui, &format!("Use {} Instead", o.name), widgets::Look::Plain).clicked()
        {
            ide.settings.plugin.insert(MODEL.into(), o.id.into());
            ide.save_settings();
        }
        // A company's model, when a key is here already.
        if let Some(p) = cloud::PROVIDERS
            .into_iter()
            .find(|p| cloud::key(&ide.env, *p).is_some())
            && widgets::button(ui, &format!("Use {} Instead", p.name()), widgets::Look::Plain).clicked()
        {
            ide.settings.plugin.insert(ENGINE.into(), p.id().into());
            ide.save_settings();
        }
    });
}

fn welcome(ui: &mut Ui, ide: &mut Ide) {
    let p = theme::p();
    ui.add_space(20.0);
    ui.vertical_centered(|ui| {
        ui.set_max_width(320.0);
        let (r, _) = ui.allocate_exact_size(vec2(32.0, 32.0), egui::Sense::hover());
        icons::color(ui.painter(), "ai-assistant", r.center(), 28.0, p.accent);
        ui.add_space(8.0);
        ui.label(
            RichText::new("Ask about your code")
                .font(theme::semibold(14.0))
                .color(p.text),
        );
        ui.add_space(4.0);
        ui.add(
            egui::Label::new(
                RichText::new(match engine(ide) {
                    Engine::Local(_) => "The selection, or the lines around the caret, go with the question. \
                         Answers come from a small model on this computer: read them before you use them."
                        .to_string(),
                    Engine::Cloud(pr, m) => format!(
                        "The selection, or the lines around the caret, go with the question to {} \
                         ({m}), under its terms. Read the answers before you use them.",
                        pr.name()
                    ),
                })
                .color(p.dim),
            )
            .wrap(),
        );
    });
    ui.add_space(14.0);
    let can = ide.editor().is_some();
    for (label, question) in QUICK {
        if widgets::menu_item(ui, "ai-assistant", label, "", can).clicked() {
            send(ide, question.to_string());
        }
    }
    if !can {
        ui.add_space(4.0);
        ui.label(
            RichText::new("Open a file to ask about its code.")
                .font(theme::ui(12.0))
                .color(p.faint),
        );
    }
}

/// Questions a click asks, here and in the editor's menu.
pub const QUICK: [(&str, &str); 3] = [
    ("Explain Code", "Explain what this code does, step by step."),
    (
        "Find Problems",
        "Find bugs and problems in this code. For each, say where it is and how to fix it.",
    ),
    (
        "Write Tests",
        "Write unit tests for this code, with the test framework the code most likely uses.",
    ),
];

fn turns(ui: &mut Ui, ide: &mut Ide) {
    let p = theme::p();
    let busy = ide.part::<Chat>().busy();
    let loading = ide
        .part::<Chat>()
        .live
        .as_ref()
        .and_then(|l| l.shared.lock().ok()?.loading.clone());
    let count = ide.part::<Chat>().turns.len();
    for i in 0..count {
        let chat = ide.part::<Chat>();
        let t = &chat.turns[i];
        let last = i + 1 == count;
        if t.user {
            let (text, about) = (t.text.clone(), t.about.clone());
            Frame::new()
                .fill(p.field)
                .corner_radius(theme::R_CARD)
                .inner_margin(Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(egui::Label::new(RichText::new(text).color(p.text)).wrap());
                    if let Some(a) = about {
                        ui.add_space(2.0);
                        ui.label(RichText::new(a).font(theme::ui(11.5)).color(p.faint));
                    }
                });
            ui.add_space(10.0);
            continue;
        }
        let (text, model, stopped, error) = (t.text.clone(), t.model.clone(), t.stopped, t.error.clone());
        let note = t.note.clone();
        let warning = t.warning.clone();
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), egui::Sense::hover());
            icons::color(ui.painter(), "ai-assistant", r.center(), 14.0, p.accent);
            ui.label(
                RichText::new(model.as_deref().unwrap_or(model::NAME))
                    .font(theme::ui(11.5))
                    .color(p.faint),
            );
        });
        ui.add_space(2.0);
        if let Some(w) = warning {
            ui.add(egui::Label::new(RichText::new(w).font(theme::ui(12.0)).color(p.yellow)).wrap());
            ui.add_space(4.0);
        }
        if text.is_empty() && last && busy {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(12.0).color(p.dim));
                let what = match &loading {
                    Some(name) => format!("Loading {name}…"),
                    None if model.as_deref().is_some_and(|m| m.contains(" · ")) => {
                        "Waiting for the answer…".to_string()
                    }
                    None => "Reading the question…".to_string(),
                };
                ui.label(RichText::new(what).color(p.dim));
            });
        } else {
            answer(ui, ide, i, &text);
        }
        if let Some(e) = error {
            ui.add_space(4.0);
            ui.add(egui::Label::new(RichText::new(e).color(p.red)).wrap());
        } else if stopped {
            ui.add_space(2.0);
            ui.label(RichText::new("Stopped.").font(theme::ui(11.5)).color(p.faint));
        } else if let Some(n) = note {
            ui.add_space(2.0);
            ui.add(egui::Label::new(RichText::new(n).font(theme::ui(11.5)).color(p.yellow)).wrap());
        }
        ui.add_space(14.0);
    }
}

/// An answer: its text as Markdown, its code in blocks with Copy and Insert.
fn answer(ui: &mut Ui, ide: &mut Ide, turn: usize, text: &str) {
    for (n, seg) in segments(text).into_iter().enumerate() {
        match seg {
            Seg::Text(t) => {
                if !t.trim().is_empty() {
                    markdown::show(ui, t.trim_matches('\n'));
                }
            }
            Seg::Code { lang, code } => code_block(ui, ide, (turn, n), lang, code),
        }
    }
}

fn code_block(ui: &mut Ui, ide: &mut Ide, at: (usize, usize), lang: &str, code: &str) {
    let p = theme::p();
    let job = coloured(ide, lang, code);
    Frame::new()
        .fill(p.editor)
        .stroke(egui::Stroke::new(1.0, p.line))
        .corner_radius(theme::R_FIELD)
        .inner_margin(Margin {
            left: 8,
            right: 4,
            top: 2,
            bottom: 8,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(if lang.is_empty() { "code" } else { lang })
                        .font(theme::ui(11.5))
                        .color(p.faint),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let can = ide.editor().is_some();
                    ui.add_enabled_ui(can, |ui| {
                        if widgets::icon_button(ui, "insert", "Insert at Caret (in place of the selection)", false)
                            .clicked()
                        {
                            insert(ide, code);
                        }
                    });
                    if widgets::icon_button(ui, "copy", "Copy", false).clicked() {
                        ui.ctx().copy_text(code.trim_end().to_string());
                        ide.note(Tone::Info, "Copied", "");
                    }
                });
            });
            ScrollArea::horizontal()
                .id_salt(("ai code", at))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.add(egui::Label::new(job).extend());
                });
        });
    ui.add_space(6.0);
}

/// Puts code at the caret of the editor last used, in place of its selection; one
/// Undo takes it back.
fn insert(ide: &mut Ide, code: &str) {
    let syntaxes = ide.syntaxes.clone();
    let Some(ed) = ide.editor_mut() else { return };
    let r = ed.carets.primary().range();
    let code = code.trim_end_matches('\n').to_string();
    ed.edit(&syntaxes, |b, c, _| {
        let (line, col) = b.line_col(r.start);
        let before = b.line_text(line).chars().take(col).collect::<String>();
        // At the start of a line, the code becomes lines of its own, indented as the
        // code above it; elsewhere, or over a selection that ends inside a line, it goes
        // in as it is.
        let code = if takes_lines(&before, r.is_empty(), b.line_col(r.end).1) {
            let indent = (0..line)
                .rev()
                .map(|l| b.line_text(l))
                .find(|t| !t.trim().is_empty())
                .map(|t| t.chars().take_while(|c| c.is_whitespace()).collect::<String>())
                .unwrap_or_default();
            as_lines(&code, &indent, &before)
        } else {
            code
        };
        b.break_undo();
        b.apply(vec![Edit::new(r, code)], c, EditKind::Other);
        b.break_undo();
    });
}

/// Whether code put in becomes lines of its own: only blanks before the caret, and no
/// selection, or one that ends at the start of a line (whole lines).
fn takes_lines(before: &str, nothing_selected: bool, end_col: usize) -> bool {
    before.trim().is_empty() && (nothing_selected || end_col == 0)
}

/// Code put in at the start of a line (after `before`, only blanks): each line
/// indented as `indent`, ended by a line break so what was on the line follows. (A
/// buffer holds `\n` whatever the file has; it writes the file's own on saving.)
fn as_lines(code: &str, indent: &str, before: &str) -> String {
    let lead = code
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.len() - l.trim_start().len())
        .min()
        .unwrap_or(0);
    let mut out = String::new();
    for (n, l) in code.lines().enumerate() {
        if n > 0 {
            out.push('\n');
        }
        if l.trim().is_empty() {
            continue;
        }
        // The first line follows the blanks already before the caret.
        let pad = if n == 0 {
            indent.get(before.len()..).unwrap_or("")
        } else {
            indent
        };
        out.push_str(pad);
        out.push_str(&l[lead.min(l.len() - l.trim_start().len())..]);
    }
    out.push('\n');
    out
}

/// The code in the theme's colours, by the language its fence names.
fn coloured(ide: &mut Ide, lang: &str, code: &str) -> LayoutJob {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (lang, code, theme::p().dark).hash(&mut h);
    let key = h.finish();
    if let Some(j) = ide.part::<Chat>().coloured.get(&key) {
        return j.clone();
    }
    let p = theme::p();
    let format = |c| TextFormat::simple(theme::mono(12.5), c);
    let code = code.trim_end_matches('\n');
    let id = language_of(ide, lang);
    let buffer = Buffer::new(code);
    let tokens = id
        .and_then(|l| ide.syntaxes.parse(l, &buffer))
        .map(|s| s.tokens(buffer.rope(), 0..code.len()))
        .unwrap_or_default();
    let mut job = LayoutJob::default();
    let mut at = 0;
    for (r, t) in tokens {
        if r.start < at || r.end > code.len() || !code.is_char_boundary(r.start) || !code.is_char_boundary(r.end) {
            continue;
        }
        if r.start > at {
            theme::append_code(&mut job, &code[at..r.start], format(p.text), false);
        }
        let c = if t == Token::Text { p.text } else { theme::token(t) };
        theme::append_code(&mut job, &code[r.clone()], format(c), false);
        at = r.end;
    }
    if at < code.len() {
        theme::append_code(&mut job, &code[at..], format(p.text), false);
    }
    // A cache of one conversation, emptied by New Chat; not to grow without end.
    let chat = ide.part::<Chat>();
    if chat.coloured.len() > 200 {
        chat.coloured.clear();
    }
    // Only a finished block is kept: one still coming changes every frame.
    if !ide.part::<Chat>().busy() {
        ide.part::<Chat>().coloured.insert(key, job.clone());
    }
    job
}

/// The language a fence names, as the IDE knows it: by its id, its name, or a file
/// ending. The edition's languages answer; the window knows none of its own.
fn language_of(ide: &Ide, fence: &str) -> Option<&'static str> {
    let f = fence.trim().to_ascii_lowercase();
    if f.is_empty() || f.contains(['/', '\\']) {
        return None;
    }
    let by_name = ide
        .registry
        .languages
        .iter()
        .find(|l| l.id == f || l.name.eq_ignore_ascii_case(&f));
    by_name
        .or_else(|| ide.registry.language_of(Path::new(&format!("x.{f}"))))
        .map(|l| l.id)
}

fn ask_box(ui: &mut Ui, ide: &mut Ide) {
    let p = theme::p();
    let busy = ide.part::<Chat>().busy();
    let attached = code_at(ide).map(|(about, _)| about);
    ui.add_space(6.0);
    // What goes along with the question, and a way to leave it out.
    ui.horizontal(|ui| {
        let leave_out = ide.part::<Chat>().leave_out;
        match &attached {
            Some(about) if !leave_out => {
                ui.label(RichText::new(about).font(theme::ui(11.5)).color(p.dim));
                if widgets::icon_button(ui, "close", "Leave the code out", false).clicked() {
                    ide.part::<Chat>().leave_out = true;
                }
            }
            Some(_) => {
                if ui
                    .link(RichText::new("Send the code at the caret too").font(theme::ui(11.5)))
                    .clicked()
                {
                    ide.part::<Chat>().leave_out = false;
                }
            }
            None => {
                ui.label(RichText::new("No code goes along").font(theme::ui(11.5)).color(p.faint));
            }
        }
    });
    let id = Id::unique("ai ask");
    let chat = ide.part::<Chat>();
    // Enter asks; Shift+Enter starts a new line.
    let enter = ui.memory(|mem| mem.has_focus(id)) && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
    Frame::new()
        .fill(p.field)
        .stroke(egui::Stroke::new(1.0, p.field_edge))
        .corner_radius(theme::R_FIELD)
        .inner_margin(Margin::symmetric(8, 6))
        .show(ui, |ui| {
            let r = ui.add_sized(
                vec2(ui.available_width(), 44.0),
                egui::TextEdit::multiline(&mut chat.input)
                    .id(id)
                    .desired_rows(2)
                    .hint_text(RichText::new("Ask about the code…").color(p.faint))
                    .frame(egui::Frame::NONE),
            );
            if chat.focus {
                r.request_focus();
                chat.focus = false;
            }
        });
    ui.add_space(4.0);
    let mut go = enter && !busy;
    ui.horizontal(|ui| {
        // The models here, then the chosen model of each company with a key.
        let mut choices: Vec<Engine> = model::installed_models(&ide.env)
            .into_iter()
            .map(Engine::Local)
            .collect();
        for p in cloud::PROVIDERS {
            let m = cloud_model(ide, p);
            if cloud::key(&ide.env, p).is_some() && !m.is_empty() {
                choices.push(Engine::Cloud(p, m));
            }
        }
        let names: Vec<String> = choices.iter().map(Engine::label).collect();
        // The model's whole name, with room left for Send.
        let width = (ui.available_width() - 72.0).clamp(140.0, 280.0);
        if let Some(n) = widgets::dropdown(ui, Id::unique("ai model"), &engine(ide).label(), &names, width)
            && let Some(pick) = choices.get(n)
        {
            match pick {
                Engine::Local(m) => {
                    ide.settings.plugin.insert(MODEL.into(), m.id.into());
                    ide.settings.plugin.insert(ENGINE.into(), "local".into());
                }
                Engine::Cloud(p, _) => {
                    ide.settings.plugin.insert(ENGINE.into(), p.id().into());
                }
            }
            ide.save_settings();
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if busy {
                if widgets::button(ui, "Stop", widgets::Look::Plain).clicked() {
                    stop(ide);
                }
            } else {
                let some = !ide.part::<Chat>().input.trim().is_empty();
                ui.add_enabled_ui(some, |ui| {
                    if widgets::button(ui, "Send", widgets::Look::Main).clicked() {
                        go = true;
                    }
                });
            }
        });
    });
    if go {
        let q = std::mem::take(&mut ide.part::<Chat>().input);
        send(ide, q);
        ide.part::<Chat>().focus = true;
    }
}

/// A piece of an answer: text, or a fenced block of code (maybe still coming).
#[derive(Debug, PartialEq)]
enum Seg<'a> {
    Text(&'a str),
    Code { lang: &'a str, code: &'a str },
}

fn segments(text: &str) -> Vec<Seg<'_>> {
    let mut out = Vec::new();
    let mut rest = text;
    loop {
        // A fence starts a line.
        let open = rest
            .match_indices("```")
            .find(|(i, _)| *i == 0 || rest.as_bytes()[i - 1] == b'\n');
        let Some((i, _)) = open else {
            out.push(Seg::Text(rest));
            return out;
        };
        out.push(Seg::Text(&rest[..i]));
        let after = &rest[i + 3..];
        let (lang, body) = match after.find('\n') {
            Some(n) => (after[..n].trim(), &after[n + 1..]),
            // Only the fence so far.
            None => (after.trim(), ""),
        };
        let close = body
            .match_indices("```")
            .find(|(j, _)| *j == 0 || body.as_bytes()[j - 1] == b'\n');
        match close {
            Some((j, _)) => {
                out.push(Seg::Code { lang, code: &body[..j] });
                let tail = &body[j + 3..];
                rest = tail.strip_prefix('\n').unwrap_or(tail);
            }
            None => {
                out.push(Seg::Code { lang, code: body });
                return out;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_whole_lines_take_lines() {
        assert!(takes_lines("  ", true, 2));
        assert!(takes_lines("", false, 0), "whole lines selected");
        assert!(!takes_lines("", false, 7), "a selection that ends inside a line");
        assert!(!takes_lines("let x = ", true, 8), "after code on the line");
    }

    #[test]
    fn code_at_a_line_start_is_lines_of_its_own() {
        let code = "f() {\n  return 1;\n}";
        assert_eq!(as_lines(code, "  ", ""), "  f() {\n    return 1;\n  }\n");
        // Blanks already before the caret are kept, not doubled.
        assert_eq!(as_lines(code, "  ", "  "), "f() {\n    return 1;\n  }\n");
    }

    #[test]
    fn answers_are_split_into_text_and_code() {
        let a = "Here:\n```ts\nconst a = 1;\n```\nThat is all.";
        assert_eq!(
            segments(a),
            vec![
                Seg::Text("Here:\n"),
                Seg::Code {
                    lang: "ts",
                    code: "const a = 1;\n"
                },
                Seg::Text("That is all."),
            ]
        );
        // Still coming: the block shows as far as it goes.
        assert_eq!(
            segments("x\n```css\na {"),
            vec![
                Seg::Text("x\n"),
                Seg::Code {
                    lang: "css",
                    code: "a {"
                }
            ]
        );
        // Backticks inside a line are not a fence.
        assert_eq!(segments("use ```a``` here"), vec![Seg::Text("use ```a``` here")]);
    }

    fn turn(user: bool, sent: &str) -> Turn {
        Turn {
            user,
            text: sent.into(),
            sent: sent.into(),
            about: None,
            model: None,
            warning: None,
            stopped: false,
            error: None,
            note: None,
        }
    }

    #[test]
    fn a_long_conversation_leaves_the_oldest_out() {
        let big = "x".repeat(MOST_SENT / 2);
        let ts = vec![
            turn(true, &big),
            turn(false, &big),
            turn(true, &big),
            turn(false, "b"),
            turn(true, "last"),
        ];
        let m = conversation(&ts, MOST_SENT);
        assert_eq!(m[0].role, "system");
        assert_eq!(m.last().map(|m| m.content.as_str()), Some("last"));
        assert!(m.iter().map(|m| m.content.len()).sum::<usize>() <= MOST_SENT + SYSTEM.len());
        // Questions and answers stay in turn.
        assert_eq!(m[1].role, "user");
        // A short one is sent whole, the same every time.
        let short = vec![turn(true, "a"), turn(false, "b"), turn(true, "c")];
        let roles: Vec<_> = conversation(&short, MOST_SENT).iter().map(|m| m.role.clone()).collect();
        assert_eq!(roles, ["system", "user", "assistant", "user"]);
    }
}
