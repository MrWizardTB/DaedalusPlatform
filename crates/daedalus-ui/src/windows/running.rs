//! Programs that run: their output, the debugger, and the terminal.

use daedalus_platform::ext::{DebugCommand, Step, Value};
use egui::{Align2, Id, Rect, ScrollArea, Stroke, Ui, pos2, vec2};

use crate::console::Target;
use crate::debug::{Session, State, show_frame};
use crate::ext::{Side, ToolWindow};
use crate::ide::{Ide, Tone};
use crate::shell::window_tab;
use crate::widgets::{self, area, empty, field, icon_button, icon_button_sized, row, text};
use crate::{icons, run, theme};

pub fn open_target(ide: &mut Ide, t: Target) {
    match t {
        Target::Url(u) => ide.open_url(&u),
        Target::File(p, l, c) => ide.open_at(&p, l, c),
    }
}

pub struct Run;

impl ToolWindow for Run {
    fn id(&self) -> &'static str {
        "run"
    }
    fn title(&self) -> &'static str {
        "Run"
    }
    fn icon(&self) -> &'static str {
        "play"
    }
    fn side(&self) -> Side {
        Side::Bottom
    }
    fn keys(&self) -> &'static str {
        "Alt+4"
    }
    fn alert(&self, ide: &Ide) -> bool {
        ide.runs.any()
    }

    fn tabs(&mut self, ui: &mut Ui, ide: &mut Ide) {
        let mut close = None;
        for i in 0..ide.runs.list.len() {
            let r = &ide.runs.list[i];
            let icon = ide.registry.run_type(&r.config.kind).map_or("package", |t| t.icon());
            let (go, x) = window_tab(ui, icon, &r.console.title, i == ide.runs.active, r.console.running());
            if go {
                ide.runs.active = i;
            }
            if x {
                close = Some(i);
            }
        }
        if let Some(i) = close {
            run::close(ide, i);
        }
    }

    fn header(&mut self, ui: &mut Ui, ide: &mut Ide) {
        if let Some(r) = ide.runs.list.get_mut(ide.runs.active)
            && icon_button(ui, "delete", "Clear", false).clicked()
        {
            r.console.clear();
        }
    }

    fn ui(&mut self, ui: &mut Ui, ide: &mut Ide) {
        output(ui, ide, false);
    }
}

/// The output of the active run, with its buttons at the left.
fn output(ui: &mut Ui, ide: &mut Ide, debug: bool) {
    let p = theme::p();
    let all = ui.available_rect_before_wrap();
    let at = if debug {
        let id = ide.debug.session.as_ref().map(|s| s.console);
        ide.runs
            .list
            .iter()
            .position(|r| Some(r.console.id) == id)
            .or_else(|| ide.runs.list.iter().rposition(|r| r.debug))
    } else {
        (ide.runs.active < ide.runs.list.len()).then_some(ide.runs.active)
    };
    let Some(at) = at else {
        ui.painter().rect_filled(all, 0.0, p.editor);
        let keys = ide.keys_of(if debug { "debug" } else { "run" });
        empty(
            ui,
            "Nothing has run yet",
            &format!("{keys} starts the chosen configuration."),
        );
        return;
    };
    let mut body = all;
    if !debug {
        let side = Rect::from_min_size(all.min, vec2(38.0, all.height()));
        body.min.x = side.right();
        area(ui, "side", side.shrink2(vec2(6.0, 6.0)), |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            let config = ide.runs.list[at].config.clone();
            let running = ide.runs.list[at].console.running();
            if icon_button_sized(
                ui,
                "rerun",
                &format!("Run again  {}", ide.keys_of("run")),
                false,
                26.0,
                Some(p.green),
            )
            .clicked()
            {
                run::start(ide, config.clone(), false);
            }
            ui.add_enabled_ui(running, |ui| {
                let c = if running { p.red } else { p.faint };
                if icon_button_sized(
                    ui,
                    "stop-square",
                    &format!("Stop  {}", ide.keys_of("stop")),
                    false,
                    26.0,
                    Some(c),
                )
                .clicked()
                {
                    ide.runs.stop(&config.name);
                }
            });
        });
    }
    let dir = ide.project.as_ref().map(|p| p.root.clone()).unwrap_or_default();
    let size = ide.settings.font_size;
    let r = area(ui, "output", body, |ui| ide.runs.list[at].console.show(ui, size, &dir));
    if let Some(t) = r {
        open_target(ide, t);
    }
}

pub struct Terminal;

impl ToolWindow for Terminal {
    fn id(&self) -> &'static str {
        "terminal"
    }
    fn title(&self) -> &'static str {
        "Terminal"
    }
    fn icon(&self) -> &'static str {
        "terminal"
    }
    fn side(&self) -> Side {
        Side::Bottom
    }
    fn keys(&self) -> &'static str {
        "Alt+F12"
    }

    fn tabs(&mut self, ui: &mut Ui, ide: &mut Ide) {
        let mut close = None;
        for i in 0..ide.runs.shells.len() {
            let (go, x) = window_tab(ui, "terminal", &ide.runs.shells[i].title, i == ide.runs.shell, false);
            if go {
                ide.runs.shell = i;
                ide.runs.shells[i].focus = true;
            }
            if x {
                close = Some(i);
            }
        }
        if ide.trusted && icon_button(ui, "add", "New terminal", false).clicked() {
            run::new_shell(ide, None);
        }
        if let Some(i) = close {
            ide.runs.shells.remove(i);
            ide.runs.shell = ide.runs.shell.min(ide.runs.shells.len().saturating_sub(1));
            if ide.runs.shells.is_empty() {
                ide.layout.bottom = "";
            }
        }
    }

    fn ui(&mut self, ui: &mut Ui, ide: &mut Ide) {
        ui.painter()
            .rect_filled(ui.available_rect_before_wrap(), 0.0, theme::p().editor);
        if !ide.trusted {
            empty(ui, "The terminal is off in safe mode", "Trust the project to use it.");
            return;
        }
        if ide.runs.shells.is_empty() {
            // Closing the last tab closes the window; only opening it gets here.
            if ide.layout.bottom != "terminal" {
                return;
            }
            run::new_shell(ide, None);
        }
        let focus = ide.layout.focus == "terminal";
        let dir = ide.project.as_ref().map(|p| p.root.clone()).unwrap_or_default();
        let size = ide.settings.font_size;
        let at = ide.runs.shell;
        let Some(c) = ide.runs.shells.get_mut(at) else { return };
        c.focus |= focus;
        if let Some(t) = c.show(ui, size, &dir) {
            open_target(ide, t);
        }
    }
}

#[derive(Default)]
pub struct Debug {
    /// The console instead of the variables.
    console: bool,
    ask: String,
}

impl ToolWindow for Debug {
    fn id(&self) -> &'static str {
        "debug"
    }
    fn title(&self) -> &'static str {
        "Debug"
    }
    fn icon(&self) -> &'static str {
        "bug"
    }
    fn side(&self) -> Side {
        Side::Bottom
    }
    fn keys(&self) -> &'static str {
        "Alt+5"
    }
    fn available(&self, ide: &Ide) -> bool {
        ide.registry.run_types.iter().any(|t| t.debugs())
    }
    fn alert(&self, ide: &Ide) -> bool {
        ide.debug.session.is_some()
    }

    fn tabs(&mut self, ui: &mut Ui, ide: &mut Ide) {
        for (name, console) in [("Variables", false), ("Console", true)] {
            let p = theme::p();
            let g = ui.painter().layout_no_wrap(name.into(), theme::ui(13.0), p.text);
            let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 24.0, crate::shell::HEAD), egui::Sense::click());
            if self.console == console {
                ui.painter()
                    .hline(r.x_range(), r.bottom() - 1.5, Stroke::new(3.0, p.accent));
            } else if resp.hovered() {
                ui.painter().rect_filled(r, 0.0, p.hover);
            }
            ui.painter().galley(r.center() - g.size() / 2.0, g, p.text);
            if resp.clicked() {
                self.console = console;
            }
        }
        let Some(s) = &ide.debug.session else { return };
        ui.add_space(12.0);
        let (paused, running) = (s.paused(), s.state == State::Running);
        let mut send = None;
        for (icon, name, id, on, c) in [
            ("play", "Resume", "resume", paused, DebugCommand::Resume),
            ("pause", "Pause", "", running, DebugCommand::Pause),
            (
                "step-over",
                "Step over",
                "step-over",
                paused,
                DebugCommand::Step(Step::Over),
            ),
            (
                "step-into",
                "Step into",
                "step-into",
                paused,
                DebugCommand::Step(Step::Into),
            ),
            (
                "step-out",
                "Step out",
                "step-out",
                paused,
                DebugCommand::Step(Step::Out),
            ),
        ] {
            let tip = format!("{name}  {}", ide.keys_of(id));
            ui.add_enabled_ui(on, |ui| {
                if icon_button(ui, icon, &tip, false).clicked() {
                    send = Some(c);
                }
            });
        }
        if let Some(c) = send {
            ide.debug.send(c);
        }
        let name = ide
            .runs
            .list
            .iter()
            .find(|r| r.console.id == s.console)
            .map(|r| r.config.name.clone());
        if icon_button_sized(ui, "stop-square", "Stop", false, 26.0, Some(theme::p().red)).clicked()
            && let Some(n) = name
        {
            ide.runs.stop(&n);
        }
    }

    fn ui(&mut self, ui: &mut Ui, ide: &mut Ide) {
        let p = theme::p();
        let all = ui.available_rect_before_wrap();
        ui.painter().rect_filled(all, 0.0, p.editor);
        if self.console || ide.debug.session.is_none() {
            output(ui, ide, true);
            return;
        }
        let Some(mut s) = ide.debug.session.take() else { return };
        let mut jump = false;
        match &s.state {
            State::Connecting => empty(ui, "Connecting…", ""),
            State::Running => {
                let n = ide.debug.breakpoints.len();
                let hint = if n == 0 {
                    "Click beside a line number to stop there."
                } else {
                    "It stops at the next breakpoint."
                };
                empty(ui, "The program is running", hint);
            }
            State::Paused(reason) => {
                let reason = reason.clone();
                let left = Rect::from_min_size(all.min, vec2((all.width() * 0.34).min(420.0), all.height()));
                let right = Rect::from_min_max(pos2(left.right() + 1.0, all.top()), all.max);
                ui.painter()
                    .vline(left.right() + 0.5, all.y_range(), Stroke::new(1.0, p.line));
                area(ui, "frames", left, |ui| jump = frames(ui, &mut s, &reason));
                area(ui, "values", right, |ui| values(ui, &mut s, &mut self.ask));
            }
        }
        ide.debug.session = Some(s);
        if jump {
            show_frame(ide);
        }
    }
}

fn frames(ui: &mut Ui, s: &mut Session, reason: &str) -> bool {
    let p = theme::p();
    let mut to = None;
    ui.spacing_mut().item_spacing.y = 0.0;
    ui.add_space(4.0);
    crate::shell::label(ui, reason);
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        for (i, f) in s.frames.iter().enumerate() {
            let (r, resp) = row(ui, 25.0, i == s.frame, &f.name);
            let t = text(
                ui.painter(),
                pos2(r.left() + 16.0, r.center().y),
                Align2::LEFT_CENTER,
                &f.name,
                theme::ui(13.0),
                p.text,
                r.width() * 0.6,
            );
            let place = f
                .file
                .as_ref()
                .map(|q| format!("{}:{}", q.file_name().unwrap_or_default().to_string_lossy(), f.line + 1))
                .unwrap_or_default();
            text(
                ui.painter(),
                pos2(t.right() + 10.0, r.center().y),
                Align2::LEFT_CENTER,
                &place,
                theme::ui(12.0),
                p.dim,
                r.right() - t.right() - 24.0,
            );
            if resp.clicked() {
                to = Some(i);
            }
        }
    });
    if let Some(i) = to {
        s.frame = i;
        s.open_scope();
    }
    to.is_some()
}

fn values(ui: &mut Ui, s: &mut Session, ask: &mut String) {
    let w = ui.available_width() - 24.0;
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.add_space(12.0);
        let id = Id::unique("evaluate");
        let r = field(ui, id, ask, "Evaluate an expression, then Enter", w);
        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !ask.trim().is_empty() {
            s.evaluate(ask.trim());
            ask.clear();
            r.request_focus();
        }
    });
    ui.add_space(4.0);
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for (text_, r) in s.asked.clone().iter().rev().take(20) {
            let v = match r {
                Some(Ok(v)) => Value {
                    name: text_.clone(),
                    ..v.clone()
                },
                Some(Err(e)) => Value {
                    name: text_.clone(),
                    text: e.clone(),
                    kind: "error".into(),
                    reference: None,
                },
                None => Value {
                    name: text_.clone(),
                    text: "…".into(),
                    ..Value::default()
                },
            };
            value(ui, s, &v, 0);
        }
        let scopes = s.frames.get(s.frame).map(|f| f.scopes.clone()).unwrap_or_default();
        for v in &scopes {
            value(ui, s, v, 0);
        }
    });
}

fn value(ui: &mut Ui, s: &mut Session, v: &Value, depth: usize) {
    let p = theme::p();
    let (r, resp) = row(ui, 24.0, false, &v.name);
    let x = r.left() + 18.0 + depth as f32 * 16.0;
    let y = r.center().y;
    let open = v.reference.as_ref().is_some_and(|k| s.open.contains(k));
    if v.reference.is_some() {
        icons::mono(
            ui.painter(),
            if open { "chevron-down" } else { "chevron-right" },
            pos2(x, y),
            12.0,
            p.dim,
        );
    }
    let t = text(
        ui.painter(),
        pos2(x + 12.0, y),
        Align2::LEFT_CENTER,
        &v.name,
        theme::mono(12.5),
        theme::token(daedalus_platform::syntax::Token::Property),
        r.width() * 0.4,
    );
    if !v.text.is_empty() {
        let c = match v.kind.as_str() {
            "string" => p.green,
            "number" | "boolean" | "bigint" => p.blue,
            "error" => p.red,
            _ => p.text,
        };
        let t = text(
            ui.painter(),
            pos2(t.right(), y),
            Align2::LEFT_CENTER,
            " = ",
            theme::mono(12.5),
            p.dim,
            40.0,
        );
        text(
            ui.painter(),
            pos2(t.right(), y),
            Align2::LEFT_CENTER,
            &v.text,
            theme::mono(12.5),
            c,
            r.right() - t.right() - 16.0,
        );
    }
    resp.context_menu(|ui| {
        if widgets::menu_item(ui, "copy", "Copy Value", "", true).clicked() {
            ui.copy_text(v.text.clone());
            ui.close();
        }
    });
    let Some(k) = &v.reference else { return };
    if resp.clicked() {
        s.expand(k);
    }
    if open && depth < 12 {
        for c in s.children.get(k).cloned().unwrap_or_default() {
            value(ui, s, &c, depth + 1);
        }
    }
}

impl Ide {
    /// Opens a web address in the user's browser.
    pub fn open_url(&mut self, url: &str) {
        if url.starts_with("http://") || url.starts_with("https://") {
            self.ctx.open_url(egui::OpenUrl::new_tab(url));
        } else {
            self.note(Tone::Warning, "This address was not opened", url);
        }
    }
}
