//! Two versions of a file side by side.

use std::path::{Path, PathBuf};

use daedalus_platform::ext::Registry;
use daedalus_platform::git::{self, Hunk};
use daedalus_platform::syntax::{Syntax, Syntaxes, Token};
use daedalus_platform::text::Buffer;
use egui::emath::GuiRounding as _;
use egui::text::{LayoutJob, TextFormat};
use egui::{Align2, Color32, Rect, Sense, Stroke, Ui, pos2, vec2};

use crate::ide::Ide;
use crate::{theme, widgets};

struct Half {
    title: String,
    buffer: Buffer,
    syntax: Option<Syntax>,
}

pub struct DiffView {
    pub path: PathBuf,
    halves: [Half; 2],
    hunks: Vec<Hunk>,
    /// Pairs of lines beside each other, and is it a change.
    rows: Vec<(Option<usize>, Option<usize>, bool)>,
    scroll: egui::Vec2,
    at: usize,
}

fn rows(hunks: &[Hunk], old: usize, new: usize) -> Vec<(Option<usize>, Option<usize>, bool)> {
    let mut out = Vec::new();
    let (mut a, mut b) = (0, 0);
    for h in hunks {
        while a < h.old.start && b < h.new.start {
            out.push((Some(a), Some(b), false));
            (a, b) = (a + 1, b + 1);
        }
        for i in 0..h.old.len().max(h.new.len()) {
            let x = (i < h.old.len()).then(|| h.old.start + i);
            let y = (i < h.new.len()).then(|| h.new.start + i);
            out.push((x, y, true));
        }
        (a, b) = (h.old.end, h.new.end);
    }
    while a < old || b < new {
        out.push(((a < old).then_some(a), (b < new).then_some(b), false));
        (a, b) = (a + 1, b + 1);
    }
    out
}

impl DiffView {
    pub fn new(
        path: &Path,
        old: &str,
        new: &str,
        left: &str,
        right: &str,
        registry: &Registry,
        syntaxes: &Syntaxes,
    ) -> Self {
        let lang = registry.language_of(path).map(|l| l.id);
        let half = |title: &str, text: &str| {
            let buffer = Buffer::new(text);
            let syntax = lang.and_then(|l| syntaxes.parse(l, &buffer));
            Half {
                title: title.into(),
                buffer,
                syntax,
            }
        };
        let halves = [half(left, old), half(right, new)];
        let hunks = git::hunks(old, new);
        let rows = rows(&hunks, halves[0].buffer.len_lines(), halves[1].buffer.len_lines());
        let mut out = Self {
            path: path.into(),
            halves,
            hunks,
            rows,
            scroll: egui::Vec2::ZERO,
            at: 0,
        };
        out.go(0);
        out
    }

    fn go(&mut self, n: usize) {
        self.at = n;
        let row = self.hunks.get(n).and_then(|h| {
            self.rows
                .iter()
                .position(|r| r.2 && (r.0 == Some(h.old.start) || r.1 == Some(h.new.start)))
        });
        // The row height is not known yet; it is kept in rows until drawn.
        self.scroll.y = -(row.unwrap_or(0).saturating_sub(4) as f32) - 1.0;
    }
}

pub fn show(ui: &mut Ui, d: &mut DiffView, ide: &mut Ide, rect: Rect) {
    let p = theme::p();
    let size = ide.settings.font_size;
    // Rows of whole pixels, drawn on whole pixels, as in the editor.
    let ppp = ui.pixels_per_point();
    let row = (size * ide.settings.line_height * ppp).round().max(1.0) / ppp;
    ui.painter().rect_filled(rect, 0.0, p.editor);
    let bar = Rect::from_min_size(rect.min, vec2(rect.width(), 36.0));
    ui.painter().rect_filled(bar, 0.0, p.panel);
    let n = d.hunks.len();
    widgets::area(ui, "diff bar", bar.shrink2(vec2(10.0, 5.0)), |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.add_enabled_ui(n > 0, |ui| {
                if widgets::icon_button(ui, "chevron-up", "Previous change", false).clicked() {
                    d.go((d.at + n - 1) % n);
                }
                if widgets::icon_button(ui, "chevron-down", "Next change", false).clicked() {
                    d.go((d.at + 1) % n);
                }
            });
            let text = match n {
                0 => "The files are the same".to_string(),
                1 => "1 change".to_string(),
                n => format!("Change {} of {n}", d.at + 1),
            };
            ui.label(egui::RichText::new(text).color(p.dim));
            if d.path.is_file() && widgets::icon_button(ui, "file", "Open the file", false).clicked() {
                let path = d.path.clone();
                ide.jobs.post().send(move |ide| ide.open(&path));
            }
        });
    });
    let body = Rect::from_min_max(pos2(rect.left(), bar.bottom()), rect.max);
    if d.scroll.y < 0.0 {
        d.scroll.y = (-d.scroll.y - 1.0) * row;
    }
    if ui.rect_contains_pointer(body) {
        d.scroll -= ui.input(egui::InputState::smooth_scroll_delta);
    }
    let head = 26.0;
    let view = body.height() - head;
    d.scroll.y = d.scroll.y.clamp(0.0, (d.rows.len() as f32 * row - view + row).max(0.0));
    d.scroll.x = d.scroll.x.clamp(0.0, 2000.0);
    let mid = body.center().x.round_to_pixels(ppp);
    let shown = d.scroll.round_to_pixels(ppp);
    let first = (d.scroll.y / row) as usize;
    let last = (first + (view / row) as usize + 2).min(d.rows.len());
    for (side, half) in d.halves.iter().enumerate() {
        let r = if side == 0 {
            Rect::from_min_max(body.min, pos2(mid, body.max.y))
        } else {
            Rect::from_min_max(pos2(mid + 1.0, body.min.y), body.max)
        };
        let painter = ui.painter().with_clip_rect(r);
        painter.text(
            pos2(r.left() + 14.0, r.top() + head / 2.0),
            Align2::LEFT_CENTER,
            &half.title,
            theme::ui(12.0),
            p.dim,
        );
        let text_area = Rect::from_min_max(pos2(r.left(), r.top() + head), r.max);
        let painter = ui.painter().with_clip_rect(text_area);
        let digits = half.buffer.len_lines().to_string().len().max(3) as f32;
        let numbers = digits * size * 0.6 + 22.0;
        let lines: Vec<usize> = d.rows[first..last]
            .iter()
            .filter_map(|w| if side == 0 { w.0 } else { w.1 })
            .collect();
        let tokens = match (&half.syntax, lines.first(), lines.last()) {
            (Some(s), Some(a), Some(b)) => {
                let rope = half.buffer.rope();
                s.tokens(
                    rope,
                    rope.line_to_byte(*a)..rope.line_to_byte((b + 1).min(rope.len_lines())),
                )
            }
            _ => Vec::new(),
        };
        for (i, w) in d.rows[first..last].iter().enumerate() {
            let y = (text_area.top() + (first + i) as f32 * row - shown.y).round_to_pixels(ppp);
            let q = Rect::from_min_size(pos2(r.left(), y), vec2(r.width(), row));
            let (own, other) = if side == 0 { (w.0, w.1) } else { (w.1, w.0) };
            if w.2 {
                let c = match (own, other, side) {
                    (None, ..) => p.hover,
                    (_, Some(_), _) => p.changed_ground,
                    (_, None, 0) => p.removed_ground,
                    _ => p.added_ground,
                };
                painter.rect_filled(q, 0.0, c);
            }
            let Some(l) = own else { continue };
            painter.text(
                pos2(r.left() + numbers - 12.0, q.center().y),
                Align2::RIGHT_CENTER,
                (l + 1).to_string(),
                theme::mono(size),
                p.line_number,
            );
            let g = painter.layout_job(colored(&half.buffer, l, &tokens, size));
            let clip = Rect::from_min_max(pos2(r.left() + numbers, text_area.top()), r.max);
            let at = pos2(r.left() + numbers - shown.x, y + (row - g.size().y) / 2.0);
            painter.with_clip_rect(clip).galley(at, g, p.text);
        }
    }
    ui.painter().vline(mid + 0.5, body.y_range(), Stroke::new(1.0, p.line));
    ui.painter()
        .hline(rect.x_range(), body.top() + head, Stroke::new(1.0, p.line));
    // Where the changes are in the whole file.
    let track = Rect::from_min_max(pos2(body.right() - 8.0, body.top() + head), body.max);
    let r = ui.interact(track, ui.scope_id().with("diff track"), Sense::click_and_drag());
    let all = d.rows.len().max(1) as f32;
    for (i, w) in d.rows.iter().enumerate().filter(|w| w.1.2) {
        let y = track.top() + i as f32 / all * track.height();
        let c = match w {
            (None, ..) => p.green,
            (_, None, _) => p.red,
            _ => p.blue,
        };
        ui.painter().rect_filled(
            Rect::from_min_size(
                pos2(track.left() + 2.0, y),
                vec2(4.0, 2.0_f32.max(track.height() / all)),
            ),
            0.0,
            c,
        );
    }
    if let Some(q) = r.interact_pointer_pos() {
        d.scroll.y = ((q.y - track.top()) / track.height() * all * row - view / 2.0).max(0.0);
    }
}

fn colored(b: &Buffer, line: usize, tokens: &[(std::ops::Range<usize>, Token)], size: f32) -> LayoutJob {
    let text = b.line_text(line);
    let base = b.rope().line_to_byte(line);
    let mut job = LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    let f = |c: Color32| TextFormat::simple(theme::mono(size), c);
    let mut at = 0;
    for (r, t) in tokens {
        let (s, e) = (r.start.max(base) - base, r.end.saturating_sub(base).min(text.len()));
        if r.end <= base || s >= text.len() || s < at || e <= s {
            continue;
        }
        if let (Some(plain), Some(piece)) = (text.get(at..s), text.get(s..e)) {
            job.append(plain, 0.0, f(theme::token(Token::Text)));
            job.append(piece, 0.0, f(theme::token(*t)));
            at = e;
        }
    }
    job.append(text.get(at..).unwrap_or_default(), 0.0, f(theme::token(Token::Text)));
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_stand_beside_each_other() {
        let r = rows(&git::hunks("a\nb\nc", "a\nx\ny\nc"), 3, 4);
        assert_eq!(
            r,
            [
                (Some(0), Some(0), false),
                (Some(1), Some(1), true),
                (None, Some(2), true),
                (Some(2), Some(3), false)
            ]
        );
        assert_eq!(rows(&[], 2, 2).len(), 2);
    }
}
