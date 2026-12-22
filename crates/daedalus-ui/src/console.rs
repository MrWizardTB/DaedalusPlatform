//! A program in a terminal: what it printed, and the keys it gets.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use daedalus_platform::env::Env;
use daedalus_platform::ext::Launch;
use daedalus_platform::process::{Pty, PtyEvent};
use daedalus_platform::vt::{Color, Line, Screen, Style};
use egui::emath::GuiRounding as _;
use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, CursorIcon, Event, EventFilter, Key, Modifiers, Rect, Sense, Stroke, Ui, pos2, vec2};

use crate::theme;

/// What the program printed and nobody has read yet.
#[derive(Default)]
struct Inbox {
    bytes: Vec<u8>,
    ended: Option<Option<u32>>,
}

const FULL: usize = 1 << 20;

pub struct Console {
    pub id: u64,
    pub title: String,
    pub screen: Screen,
    pty: Option<Pty>,
    inbox: Arc<Mutex<Inbox>>,
    /// The exit code, once it ended.
    pub ended: Option<Option<u32>>,
    /// Lines up from the newest.
    up: f32,
    /// From and to: line and column.
    selected: Option<((usize, usize), (usize, usize))>,
    pub focus: bool,
    /// Whole lines, for a debugger that waits for one.
    pub lines: Option<std::sync::mpsc::Sender<String>>,
    rest: String,
    /// Stays in the Terminal when it ended, and says how: a generator's last words.
    pub keep: bool,
    /// A folder to make a Git repository in when it ends, if a project was made there.
    /// The folder to start Git in once the file named beside it is there.
    pub then_git: Option<(PathBuf, &'static str)>,
}

/// Something in the output that can be opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Url(String),
    File(PathBuf, usize, usize),
}

impl Console {
    pub fn start(id: u64, title: &str, env: &Env, launch: &Launch, dir: &Path, ctx: &egui::Context) -> Self {
        let inbox: Arc<Mutex<Inbox>> = Arc::default();
        let (to, wake) = (Arc::downgrade(&inbox), ctx.clone());
        let mut screen = Screen::new(100, 24, 10_000);
        let pty = Pty::start(env, launch, dir, (100, 24), move |e| {
            match e {
                PtyEvent::Output(b) => loop {
                    // A program that prints without end waits for the window.
                    let Some(inbox) = to.upgrade() else { return };
                    let Ok(mut i) = inbox.lock() else { return };
                    if i.bytes.len() < FULL {
                        i.bytes.extend(&b);
                        break;
                    }
                    drop(i);
                    drop(inbox);
                    std::thread::sleep(Duration::from_millis(4));
                },
                PtyEvent::Ended(code) => {
                    if let Some(i) = to.upgrade()
                        && let Ok(mut i) = i.lock()
                    {
                        i.ended = Some(code);
                    }
                }
            }
            wake.request_repaint();
        });
        let (pty, ended) = match pty {
            Ok(p) => (Some(p), None),
            Err(why) => {
                screen.print(&format!("\x1b[31m{why}\x1b[0m\n"));
                (None, Some(None))
            }
        };
        Self {
            id,
            title: title.into(),
            screen,
            pty,
            inbox,
            ended,
            up: 0.0,
            selected: None,
            focus: true,
            lines: None,
            rest: String::new(),
            keep: false,
            then_git: None,
        }
    }

    pub fn running(&self) -> bool {
        self.ended.is_none()
    }

    pub fn stop(&mut self) {
        if let Some(p) = self.pty.as_mut().filter(|_| self.ended.is_none()) {
            p.stop();
        }
    }

    /// Takes over what was printed. `true` when the program just ended.
    pub fn tick(&mut self) -> bool {
        let (bytes, ended) = match self.inbox.lock() {
            Ok(mut i) => (std::mem::take(&mut i.bytes), i.ended.take()),
            Err(_) => return false,
        };
        if !bytes.is_empty() {
            if let Some(to) = &self.lines {
                self.rest.push_str(&String::from_utf8_lossy(&bytes));
                while let Some(n) = self.rest.find('\n') {
                    let line: String = self.rest.drain(..=n).collect();
                    to.send(line.trim_end().to_string()).ok();
                }
            }
            let before = self.screen.lines().len();
            self.screen.feed(&bytes);
            // Reading further up stays where it is.
            if self.up > 0.0 {
                self.up += (self.screen.lines().len() - before) as f32;
            }
            let replies = std::mem::take(&mut self.screen.replies);
            if !replies.is_empty() {
                self.send(&replies);
            }
        }
        if let Some(code) = ended {
            self.ended = Some(code);
            self.pty = None;
            return true;
        }
        false
    }

    pub fn send(&mut self, bytes: &[u8]) {
        if let Some(p) = &mut self.pty {
            p.write(bytes);
        }
    }

    pub fn clear(&mut self) {
        self.screen.clear();
        self.up = 0.0;
        self.selected = None;
    }

    pub fn text(&self) -> String {
        let used = self.screen.used();
        self.screen
            .lines()
            .iter()
            .take(used)
            .map(Line::text)
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn selected_text(&self) -> String {
        let Some((a, b)) = self.selected else {
            return String::new();
        };
        let (a, b) = (a.min(b), a.max(b));
        let mut out = String::new();
        for l in a.0..=b.0 {
            let Some(line) = self.screen.lines().get(l) else { break };
            let from = if l == a.0 { a.1 } else { 0 };
            let to = if l == b.0 { b.1 } else { usize::MAX };
            let part: String = line
                .cells
                .iter()
                .enumerate()
                .filter(|(i, c)| *i >= from && *i < to && c.ch != '\0')
                .map(|c| c.1.ch)
                .collect();
            out.push_str(if line.wrapped { &part } else { part.trim_end() });
            if l < b.0 && !line.wrapped {
                out.push('\n');
            }
        }
        out
    }

    /// Draws it, and returns what was clicked in it.
    pub fn show(&mut self, ui: &mut Ui, size: f32, dir: &Path) -> Option<Target> {
        let p = theme::p();
        let rect = ui.available_rect_before_wrap();
        ui.painter().rect_filled(rect, 0.0, p.editor);
        let font = theme::mono(size);
        let cw = ui.fonts_mut(|f| f.glyph_width(&font, 'M'));
        let ppp = ui.pixels_per_point();
        let row = (size * 1.42 * ppp).round().max(1.0) / ppp;
        let inner = Rect::from_min_max(rect.min + vec2(14.0, 6.0), rect.max - vec2(10.0, 4.0)).round_to_pixels(ppp);
        let (cols, rows) = (
            ((inner.width() / cw) as usize).max(2),
            ((inner.height() / row) as usize).max(1),
        );
        if (cols, rows) != self.screen.size() && inner.height() > row * 2.0 {
            self.screen.resize(cols, rows);
            if let Some(t) = &self.pty {
                t.resize(cols as u16, rows as u16);
            }
        }
        let id = ui.scope_id().with(("console", self.id));
        let r = ui.interact(rect, id, Sense::click_and_drag());
        if std::mem::take(&mut self.focus) || r.clicked() || r.drag_started() {
            r.request_focus();
        }
        let focused = r.has_focus();
        if focused {
            let all = EventFilter {
                tab: true,
                horizontal_arrows: true,
                vertical_arrows: true,
                escape: self.running(),
            };
            ui.memory_mut(|m| m.set_focus_lock_filter(id, all));
            self.keys(ui);
        }

        // The newest lines at the bottom, but short output from the top.
        let total = if self.running() || self.screen.full_screen() {
            self.screen.lines().len()
        } else {
            self.screen.used().max(1)
        };
        let most = total.saturating_sub(rows) as f32;
        if ui.rect_contains_pointer(rect) && !self.screen.full_screen() {
            self.up += ui.input(|i| i.smooth_scroll_delta().y) / row;
        }
        self.up = self.up.clamp(0.0, most);
        let first = total.saturating_sub(rows).saturating_sub(self.up.round() as usize);
        let place = |q: egui::Pos2| {
            let l = first + ((q.y - inner.top()) / row).max(0.0) as usize;
            (l.min(total - 1), ((q.x - inner.left()) / cw + 0.5).max(0.0) as usize)
        };
        if let Some(q) = r.interact_pointer_pos() {
            if ui.input(|i| i.pointer.primary_pressed()) {
                self.selected = Some((place(q), place(q)));
            } else if r.dragged()
                && let Some(s) = &mut self.selected
            {
                s.1 = place(q);
            }
        }
        if r.double_clicked()
            && let Some((l, c)) = r.interact_pointer_pos().map(place)
        {
            let cells = self
                .screen
                .lines()
                .get(l)
                .map(|l| l.cells.iter().map(|c| c.ch).collect::<Vec<_>>())
                .unwrap_or_default();
            let word = |i: &usize| cells.get(*i).is_some_and(|c| !c.is_whitespace());
            let start = (0..c.min(cells.len())).rev().take_while(word).last().unwrap_or(c);
            let end = (c..cells.len()).take_while(word).last().map_or(c, |e| e + 1);
            self.selected = Some(((l, start), (l, end)));
        }

        let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        let marked = self.selected.map(|(a, b)| (a.min(b), a.max(b)));
        let pointer = ui.input(|i| i.pointer.hover_pos()).filter(|_| r.hovered());
        let mut open = None;
        for l in first..(first + rows + 1).min(total) {
            let Some(line) = self.screen.lines().get(l) else { break };
            let y = inner.top() + (l - first) as f32 * row;
            if let Some((a, b)) = marked.filter(|(a, b)| a != b && l >= a.0 && l <= b.0) {
                let from = if l == a.0 { a.1 } else { 0 };
                let to = if l == b.0 { b.1 } else { cols };
                let q = Rect::from_min_max(
                    pos2(inner.left() + from as f32 * cw, y),
                    pos2(inner.left() + to as f32 * cw, y + row),
                );
                painter.rect_filled(q, 0.0, p.text_selection);
            }
            draw_line(&painter, line, pos2(inner.left(), y), cw, row, &font);
            let on = pointer
                .filter(|q| q.y >= y && q.y < y + row)
                .map(|q| ((q.x - inner.left()) / cw).max(0.0) as usize);
            if let Some((range, target)) = on.and_then(|c| target_at(&line.text(), c, dir)) {
                let x = |c: usize| inner.left() + c as f32 * cw;
                painter.hline(x(range.start)..=x(range.end), y + row - 2.0, Stroke::new(1.0, p.link));
                ui.set_cursor_icon(CursorIcon::PointingHand);
                if r.clicked() {
                    open = Some(target);
                }
            }
        }
        let (cl, cc) = self.screen.cursor();
        if self.running() && self.screen.cursor_visible && cl >= first {
            let q = Rect::from_min_size(
                pos2(inner.left() + cc as f32 * cw, inner.top() + (cl - first) as f32 * row),
                vec2(cw, row),
            );
            if focused {
                painter.rect_filled(q, 1.0, p.text.gamma_multiply(0.55));
            } else {
                painter.rect_stroke(q, 1.0, Stroke::new(1.0, p.faint), egui::StrokeKind::Inside);
            }
        }
        if most > 0.0 && ui.rect_contains_pointer(rect) {
            let h = (rows as f32 / total as f32 * rect.height()).max(24.0);
            let y = rect.top() + (1.0 - self.up / most) * (rect.height() - h);
            painter.rect_filled(
                Rect::from_min_size(pos2(rect.right() - 8.0, y), vec2(5.0, h)),
                3.0,
                p.scroll.gamma_multiply(0.5),
            );
        }
        r.context_menu(|ui| {
            let some = self.selected.is_some_and(|(a, b)| a != b);
            if crate::widgets::menu_item(ui, "copy", "Copy", "Ctrl+Shift+C", some).clicked() {
                ui.copy_text(self.selected_text());
                ui.close();
            }
            if crate::widgets::menu_item(ui, "", "Copy Everything", "", true).clicked() {
                ui.copy_text(self.text());
                ui.close();
            }
            if self.running() && crate::widgets::menu_item(ui, "", "Paste", "Ctrl+Shift+V", true).clicked() {
                ui.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                r.request_focus();
                ui.close();
            }
            if crate::widgets::menu_item(ui, "delete", "Clear", "", true).clicked() {
                self.clear();
                ui.close();
            }
        });
        open
    }

    fn keys(&mut self, ui: &Ui) {
        let events = ui.input(|i| i.events.clone());
        let mut out: Vec<u8> = Vec::new();
        for e in events {
            match e {
                Event::Text(t) => out.extend(t.as_bytes()),
                Event::Paste(t) => {
                    let t = t.replace("\r\n", "\r").replace('\n', "\r");
                    if self.screen.bracketed_paste {
                        out.extend(format!("\x1b[200~{}\x1b[201~", t.replace('\x1b', "")).as_bytes());
                    } else {
                        out.extend(t.as_bytes());
                    }
                }
                // Ctrl+C copies what is marked, else it interrupts.
                Event::Copy | Event::Cut => {
                    let shift = ui.input(|i| i.modifiers.shift);
                    let marked = self.selected.is_some_and(|(a, b)| a != b);
                    if marked {
                        ui.copy_text(self.selected_text());
                        self.selected = None;
                    } else if !shift {
                        out.push(if matches!(e, Event::Copy) { 3 } else { 24 });
                    }
                }
                Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    out.extend(key_bytes(key, modifiers, self.screen.app_cursor));
                }
                _ => {}
            }
        }
        if !out.is_empty() {
            self.up = 0.0;
            self.selected = None;
            self.send(&out);
        }
    }
}

fn key_bytes(key: Key, m: Modifiers, app: bool) -> Vec<u8> {
    let n = 1 + u8::from(m.shift) + 2 * u8::from(m.alt) + 4 * u8::from(m.ctrl);
    let arrow = |c: char| {
        if n > 1 {
            format!("\x1b[1;{n}{c}")
        } else if app {
            format!("\x1bO{c}")
        } else {
            format!("\x1b[{c}")
        }
    };
    let tilde = |c: u8| {
        if n > 1 {
            format!("\x1b[{c};{n}~")
        } else {
            format!("\x1b[{c}~")
        }
    };
    let s = match key {
        Key::ArrowUp => arrow('A'),
        Key::ArrowDown => arrow('B'),
        Key::ArrowRight => arrow('C'),
        Key::ArrowLeft => arrow('D'),
        Key::Home => arrow('H'),
        Key::End => arrow('F'),
        Key::Enter if m.alt => "\x1b\r".into(),
        Key::Enter => "\r".into(),
        Key::Tab if m.shift => "\x1b[Z".into(),
        Key::Tab => "\t".into(),
        Key::Escape => "\x1b".into(),
        Key::Backspace if m.alt => "\x1b\x7f".into(),
        Key::Backspace if m.ctrl => "\x17".into(),
        Key::Backspace => "\x7f".into(),
        Key::Insert => tilde(2),
        Key::Delete => tilde(3),
        Key::PageUp => tilde(5),
        Key::PageDown => tilde(6),
        Key::F1 => "\x1bOP".into(),
        Key::F2 => "\x1bOQ".into(),
        Key::F3 => "\x1bOR".into(),
        Key::F4 => "\x1bOS".into(),
        Key::F5 => tilde(15),
        Key::F6 => tilde(17),
        Key::F7 => tilde(18),
        Key::F8 => tilde(19),
        Key::F9 => tilde(20),
        Key::F10 => tilde(21),
        Key::F11 => tilde(23),
        Key::F12 => tilde(24),
        _ if m.ctrl && !m.alt && !m.shift => {
            let name = key.name().as_bytes();
            match name {
                [c @ b'A'..=b'Z'] => return vec![c - b'A' + 1],
                _ if key == Key::Space => return vec![0],
                _ if key == Key::OpenBracket => return vec![27],
                _ if key == Key::Backslash => return vec![28],
                _ if key == Key::CloseBracket => return vec![29],
                _ => String::new(),
            }
        }
        _ => String::new(),
    };
    s.into_bytes()
}

fn colors(s: &Style) -> (Color32, Option<Color32>) {
    let p = theme::p();
    let of = |c: Color, bold: bool| match c {
        Color::Default => None,
        Color::Index(i) if bold && i < 8 => Some(theme::terminal(i + 8)),
        Color::Index(i) => Some(theme::terminal(i)),
        Color::Rgb(r, g, b) => Some(Color32::from_rgb(r, g, b)),
    };
    let (mut fg, mut bg) = (of(s.fg, s.bold).unwrap_or(p.text), of(s.bg, false));
    if s.reverse {
        (fg, bg) = (bg.unwrap_or(p.editor), Some(fg));
    }
    if s.dim {
        fg = theme::mix(fg, p.editor, 0.4);
    }
    (fg, bg)
}

fn draw_line(painter: &egui::Painter, line: &Line, at: egui::Pos2, cw: f32, row: f32, font: &egui::FontId) {
    let mut from = 0;
    while from < line.cells.len() {
        let style = line.cells[from].style;
        // A wide character ends a piece, so the columns after it stay in line.
        let mut to = from + 1;
        while to < line.cells.len()
            && line.cells[to].style == style
            && line.cells[to].ch != '\0'
            && line.cells[to - 1].ch != '\0'
            && line.cells[to].ch.is_ascii() == line.cells[from].ch.is_ascii()
        {
            to += 1;
        }
        let (fg, bg) = colors(&style);
        let x = at.x + from as f32 * cw;
        if let Some(bg) = bg {
            let q = Rect::from_min_size(pos2(x, at.y), vec2((to - from) as f32 * cw, row));
            painter.rect_filled(q, 0.0, bg);
        }
        let text: String = line.cells[from..to]
            .iter()
            .filter(|c| c.ch != '\0')
            .map(|c| c.ch)
            .collect();
        if !text.trim().is_empty() {
            let mut f = TextFormat::simple(font.clone(), fg);
            f.italics = style.italic;
            if style.underline {
                f.underline = Stroke::new(1.0, fg);
            }
            let mut job = LayoutJob::default();
            job.wrap.max_width = f32::INFINITY;
            job.append(&text, 0.0, f);
            let g = painter.layout_job(job);
            let y = at.y + (row - g.size().y) / 2.0;
            painter.galley(pos2(x, y), g.clone(), fg);
            if style.bold {
                painter.galley(pos2(x + 0.35, y), g, fg);
            }
        }
        from = to;
    }
}

/// A web address, or a file with a line, under a column of a line.
fn target_at(line: &str, col: usize, dir: &Path) -> Option<(std::ops::Range<usize>, Target)> {
    let chars: Vec<char> = line.chars().collect();
    let edge = |c: &char| c.is_whitespace() || "\"'`()[]<>|,".contains(*c);
    if chars.get(col).is_none_or(edge) {
        return None;
    }
    let start = (0..col).rev().find(|i| edge(&chars[*i])).map_or(0, |i| i + 1);
    let end = (col..chars.len()).find(|i| edge(&chars[*i])).unwrap_or(chars.len());
    let word: String = chars[start..end].iter().collect();
    let word = word.trim_end_matches(['.', ':', ';']);
    let range = start..start + word.chars().count();
    if word.starts_with("http://") || word.starts_with("https://") {
        return Some((range, Target::Url(word.into())));
    }
    let word = word.strip_prefix("file://").unwrap_or(word);
    let mut parts = word.rsplitn(3, ':').collect::<Vec<_>>();
    parts.reverse();
    let number = |s: &&str| s.parse::<usize>().ok();
    let (file, l, c) = match parts.as_slice() {
        [f, l, c] if number(l).is_some() && number(c).is_some() => ((*f).to_string(), number(l), number(c)),
        [a, b, l] if number(l).is_some() => (format!("{a}:{b}"), number(l), None),
        [f, l] => ((*f).to_string(), Some(number(l)?), None),
        [f] if f.contains(['/', '.']) => ((*f).to_string(), None, None),
        _ => return None,
    };
    let path = dir.join(file);
    let zero = |n: Option<usize>| n.unwrap_or(1).saturating_sub(1);
    path.is_file().then(|| (range, Target::File(path, zero(l), zero(c))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_and_addresses_in_the_output_are_found() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let t = |s: &str, c| target_at(s, c, dir).map(|t| t.1);
        assert_eq!(
            t("  Local: http://localhost:5173/.", 12),
            Some(Target::Url("http://localhost:5173/".into()))
        );
        assert_eq!(
            t("at run (src/lib.rs:12:5)", 12),
            Some(Target::File(dir.join("src/lib.rs"), 11, 4))
        );
        assert_eq!(
            t("src/lib.rs:12 oops", 3),
            Some(Target::File(dir.join("src/lib.rs"), 11, 0))
        );
        assert_eq!(t("src/none.rs:12", 3), None);
        assert_eq!(t("a b", 1), None);
    }

    #[test]
    fn keys_become_what_terminals_send() {
        assert_eq!(key_bytes(Key::ArrowUp, Modifiers::NONE, false), b"\x1b[A");
        assert_eq!(key_bytes(Key::ArrowUp, Modifiers::NONE, true), b"\x1bOA");
        assert_eq!(key_bytes(Key::C, Modifiers::CTRL, false), [3]);
        assert_eq!(key_bytes(Key::ArrowLeft, Modifiers::CTRL, false), b"\x1b[1;5D");
        assert!(key_bytes(Key::A, Modifiers::NONE, false).is_empty());
    }
}
