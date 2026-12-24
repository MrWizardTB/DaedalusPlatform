//! Draws an editor and turns keys and the mouse into edits.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use daedalus_platform::ext::{Outcome, TestPick};
use daedalus_platform::git::{self, LineMark};
use daedalus_platform::lsp::Severity;
use daedalus_platform::syntax::Token;
use daedalus_platform::text::ops::{self, Motion};
use daedalus_platform::text::{Caret, Carets, Edit, EditKind};
use egui::emath::GuiRounding as _;
use egui::text::{CCursor, CharIndex, LayoutJob, TextFormat};
use egui::{
    Align2, Area, Color32, CursorIcon, Event, EventFilter, Galley, Id, ImeEvent, Key, Modifiers, Order, Pos2, Rect,
    Response, Sense, Shape, Stroke, Ui, pos2, vec2,
};

use super::{Editor, wrap};
use crate::ide::Ide;
use crate::{code, icons, markdown, theme, widgets};

const FIND: f32 = 38.0;
/// Longer lines are cut on screen, not in the file.
const MAX_LINE: usize = 6000;

struct Metrics {
    row: f32,
    size: f32,
    ligatures: bool,
    /// Where the text begins, from the left edge.
    gutter: f32,
    /// Room for the run marks of tests, left of the margin's marks.
    slot: f32,
    text: Rect,
}

/// One row of a drawn line: all of it, or a piece when it wraps. The hints between
/// its characters are column (in the row) and length; `start..end` are the columns
/// of the line it shows.
struct Line {
    galley: Arc<Galley>,
    hints: Vec<(usize, usize)>,
    y: f32,
    start: usize,
    end: usize,
    /// The line's last row: the end of the line, folds and the author are drawn on it.
    last: bool,
    /// How far right the row begins: the later rows of a wrapped line are indented.
    shift: f32,
}

impl Line {
    fn x(&self, col: usize, after_hint: bool) -> f32 {
        let col = col.saturating_sub(self.start).min(self.end - self.start);
        let add: usize = self
            .hints
            .iter()
            .filter(|h| h.0 < col || (after_hint && h.0 == col))
            .map(|h| h.1)
            .sum();
        self.shift + self.galley.pos_from_cursor(CCursor::new(CharIndex(col + add))).left()
    }

    /// Where its text ends, from the left of the text area.
    fn width(&self) -> f32 {
        self.shift + self.galley.size().x
    }

    fn col(&self, x: f32) -> usize {
        let mut i = self.galley.cursor_from_pos(vec2(x - self.shift, 1.0)).index.0;
        for (at, n) in &self.hints {
            if i > *at {
                i = if i > at + n { i - n } else { *at };
            }
        }
        // Past the end of a row that goes on below is its last character, not the next row.
        let col = self.start + i;
        if !self.last && col >= self.end {
            self.end.saturating_sub(1).max(self.start)
        } else {
            col
        }
    }

    /// Is the caret at this column drawn on this row? One at a break begins the next.
    fn holds(&self, col: usize) -> bool {
        self.start <= col && (col < self.end || self.last)
    }
}

pub fn show(ui: &mut Ui, ed: &mut Editor, ide: &mut Ide, rect: Rect) {
    let p = theme::p();
    ui.painter().rect_filled(rect, 0.0, p.editor);
    ed.refresh();
    ed.update_find();
    if ed.structure_version != Some(ed.buffer.version()) || ed.marks_version != Some(ed.buffer.version()) {
        ui.request_repaint_after(Duration::from_millis(190));
    }
    let mut body = rect;
    if ed.find.open {
        let h = if ed.find.replacing { FIND * 2.0 - 4.0 } else { FIND };
        let bar = Rect::from_min_max(rect.min, pos2(rect.right(), rect.top() + h));
        body.min.y = bar.bottom();
        find_bar(ui, ed, ide, bar);
    }
    // The code around the caret is shown in the status bar, after the path of the file.
    widgets::area(ui, "text", body, |ui| text_area(ui, ed, ide, body));
    widgets::area(ui, "inspection", body, |ui| crate::shell::inspection(ui, ide, ed, body));
}

fn text_area(ui: &mut Ui, ed: &mut Editor, ide: &mut Ide, body: Rect) {
    let p = theme::p();
    // Two views of one file, in the two panes of a split, are told apart by `view`.
    let id = Id::unique(("editor", &ed.path, ed.view));
    let size = ide.settings.font_size;
    let font = theme::mono(size);
    let digits = ed.buffer.len_lines().to_string().len().max(3) as f32;
    let cw = ui.fonts_mut(|f| f.glyph_width(&font, '0'));
    let numbers = if ide.settings.line_numbers {
        digits * cw + 30.0
    } else {
        16.0
    };
    // Rows of whole pixels, on whole pixels: at a zoom such as 90 %, rows of 18.9 pixels
    // would be 18 or 19 apart, in a pattern that moves as the text scrolls, and shakes.
    let ppp = ui.pixels_per_point();
    // A file of tests has room for its run marks from the start, told by its name, so
    // the text does not move when the marks are found.
    let slot = if testable(ide, ed) {
        test_marks(ide, ed);
        18.0
    } else {
        0.0
    };
    let gutter = (numbers + 20.0 + slot).round_to_pixels(ppp);
    let m = Metrics {
        slot,
        row: (size * ide.settings.line_height * ppp).round().max(1.0) / ppp,
        size,
        ligatures: ide.settings.ligatures,
        gutter,
        text: Rect::from_min_max(pos2(body.left() + gutter, body.top() + 6.0), body.max).round_to_pixels(ppp),
    };
    // Go on from where the scroll really was, if nothing moved it since it was drawn.
    if let Some((drawn, exact)) = ed.drawn.take()
        && ed.scroll == drawn
    {
        ed.scroll = exact;
    }
    let r = ui.interact(body, id, Sense::click_and_drag());
    if ide.focus_editor {
        ide.focus_editor = false;
        ide.active_window = "";
        r.request_focus();
    }
    let focused = r.has_focus();
    if focused {
        ui.memory_mut(|mem| {
            mem.set_focus_lock_filter(
                id,
                EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: true,
                },
            );
        });
        for h in ide.editor_hooks.clone() {
            (h.keys)(ui, ed, ide);
        }
        keyboard(ui, ed, ide);
    }

    // Which lines are on the screen, and on how many rows each.
    let wrapping = ed.wrap.unwrap_or(ide.settings.soft_wrap);
    let width = wrapping.then(|| wrap_width(&m, cw));
    let map = rows_of(ui, ed, width, size, m.row);
    let total = map.total();
    let view = m.text.height();
    let most = (total as f32 * m.row - view * 0.5).max(0.0);

    if r.contains_pointer() || ui.rect_contains_pointer(body) {
        let d = ui.input(egui::InputState::smooth_scroll_delta);
        let shift = ui.input(|i| i.modifiers.shift);
        if d != egui::Vec2::ZERO {
            let d = if shift && d.x == 0.0 { vec2(d.y, 0.0) } else { d };
            ed.scroll -= d;
            ed.scroll_to = None;
        }
    }
    // The blocks the top of the screen is in; their first lines stay in sight.
    let blocks: Vec<(usize, usize)> = ed
        .outline
        .iter()
        .map(|i| (ed.buffer.line_col(i.range.start).0, ed.buffer.line_col(i.range.end).0))
        .collect();
    if ed.reveal {
        ed.reveal = false;
        let (line, col) = ed.buffer.line_col(ed.carets.primary().head);
        // Rows the sticky lines would cover if this line were at the top.
        let covered = if ide.settings.sticky_lines {
            sticky_lines(&blocks, line, 3).len() as f32
        } else {
            0.0
        };
        let y = map.row_of(line, col) as f32 * m.row;
        let mut to = ed.scroll;
        let far = y < ed.scroll.y - view || y > ed.scroll.y + view * 2.0;
        if far {
            to.y = y - view * 0.4;
        } else if y < to.y + m.row * (covered + 1.0) {
            to.y = y - m.row * (covered + 1.0);
        } else if y + m.row * 2.5 > to.y + view {
            to.y = y + m.row * 2.5 - view;
        }
        // Wrapped lines need no scrolling sideways.
        let x = col as f32 * cw;
        if wrapping {
            to.x = 0.0;
        } else if x < to.x + cw * 2.0 {
            to.x = x - cw * 8.0;
        } else if x + cw * 4.0 > to.x + m.text.width() {
            to.x = x + cw * 12.0 - m.text.width();
        }
        ed.scroll = to;
    }
    ed.scroll.y = ed.scroll.y.clamp(0.0, most);
    ed.scroll.x = if wrapping { 0.0 } else { ed.scroll.x.max(0.0) };
    // Everything below is drawn from a scroll of whole pixels, so the text moves by
    // whole pixels and never wavers between two.
    let exact = ed.scroll;
    ed.scroll = exact.round_to_pixels(ppp);
    ed.drawn = Some((ed.scroll, exact));
    let first = (ed.scroll.y / m.row) as usize;
    let top = map.line_at(first).0;
    ed.top = (top, ed.scroll.y - map.row_of(top, 0) as f32 * m.row);
    let last = (((ed.scroll.y + view) / m.row) as usize + 1).min(total);
    let mut lines: Vec<usize> = (first..last).map(|r| map.line_at(r).0).collect();
    lines.dedup();
    let (from, to) = (lines.first().copied().unwrap_or(0), lines.last().copied().unwrap_or(0));
    ed.visible = from..to + 1;

    let sticky = if ide.settings.sticky_lines {
        sticky_lines(&blocks, from, 3)
    } else {
        Vec::new()
    };
    color_tokens(ed, from, to);
    ed.color_finders.clone_from(&ide.colors);
    // One entry for each row on the screen; a wrapped line has several.
    let rows: Vec<(usize, Line)> = lines
        .iter()
        .flat_map(|&l| {
            let at = map.row_of(l, 0);
            let y = m.text.top() + at as f32 * m.row - ed.scroll.y;
            line(ui, ed, l, y.round_to_pixels(ppp), &m, &map.starts(l), map.indent(l))
                .into_iter()
                .enumerate()
                .filter(move |(k, _)| (first..last).contains(&(at + k)))
                .map(move |(_, r)| (l, r))
        })
        .collect();
    let left = m.text.left() - ed.scroll.x;
    let widest = if wrapping {
        0.0
    } else {
        rows.iter().map(|(_, l)| l.width()).fold(0.0, f32::max)
    };
    ed.scroll.x = ed
        .scroll
        .x
        .min((widest + cw * 8.0 - m.text.width()).max(ed.scroll.x - 1.0).max(0.0));
    let at = |line: usize, col: usize, after: bool| {
        let l = rows.iter().find(|r| r.0 == line && r.1.holds(col))?;
        Some(pos2(left + l.1.x(col, after), l.1.y))
    };

    // ---- grounds -----------------------------------------------------------
    let clip = Rect::from_min_max(pos2(m.text.left() - 2.0, body.top()), body.max);
    let painter = ui.painter().with_clip_rect(clip.intersect(ui.clip_rect()));
    let caret_line = ed.line();
    let full = |y: f32| Rect::from_min_size(pos2(body.left(), y), vec2(body.width(), m.row));
    let stopped = ide.debug.line_in(&ed.path);
    // The problem counts sit on the first line; it keeps its ground under them.
    let counts_at: Option<Rect> = ui.data(|d| d.get_temp(Id::unique(("problem counts", &ed.path, ed.view))));
    let mut under = None;
    let row_y = body.top() + 14.0;
    for (l, line) in &rows {
        if full(line.y).y_range().contains(row_y) {
            under = Some((full(line.y), p.editor));
        }
        let ground = if stopped == Some(*l) {
            theme::mix(p.editor, p.accent, 0.35)
        } else if *l == caret_line && ed.carets.count() == 1 {
            p.caret_line
        } else {
            continue;
        };
        ui.painter().rect_filled(full(line.y), 0.0, ground);
        if let Some((r, _)) = under.filter(|u| u.0 == full(line.y)) {
            under = Some((r, ground));
        }
    }
    let paint_range = |start: usize, end: usize, c: Color32, round: f32| {
        let ((l0, c0), (l1, c1)) = (ed.buffer.line_col(start), ed.buffer.line_col(end));
        for (l, line) in rows.iter().filter(|r| (l0..=l1).contains(&r.0)) {
            // The part of the range on this row of the line.
            let from = if *l == l0 { c0 } else { 0 };
            let till = (*l == l1).then_some(c1);
            if (!line.last && from >= line.end) || till.is_some_and(|t| t < line.start || (t == line.start && from < t))
            {
                continue;
            }
            let x0 = if *l == l0 && from >= line.start {
                line.x(from, true)
            } else {
                line.shift
            };
            let x1 = match till {
                Some(t) if line.last || t < line.end => line.x(t, false).max(x0),
                // It goes on to the next row of the line, or past its end.
                _ if !line.last => line.width(),
                _ => line.width() + cw * 0.6,
            };
            if x1 > x0 {
                let q = Rect::from_min_max(pos2(left + x0, line.y), pos2(left + x1, line.y + m.row));
                painter.rect_filled(q, round, c);
            }
        }
    };
    let (seen_from, seen_to) = (ed.buffer.pos(from, 0), ed.buffer.pos(to, usize::MAX));
    if ed.find.open {
        let start = ed.find.hits.partition_point(|h| h.end < seen_from);
        for h in ed.find.hits[start..].iter().take_while(|h| h.start <= seen_to) {
            paint_range(h.start, h.end, p.found, 2.0);
        }
    }
    let main = ed.carets.primary();
    if !main.has_selection()
        && let Some((a, b)) = ops::matching_bracket(&ed.buffer, main.head)
    {
        for i in [a, b] {
            paint_range(i, i + 1, theme::mix(p.editor, p.text, 0.2), 2.0);
        }
    }
    for c in ed.carets.iter().filter(|c| c.has_selection()) {
        paint_range(c.range().start, c.range().end, p.text_selection, 0.0);
    }
    if ide.settings.indent_guides {
        guides(&painter, ed, &rows, left, cw, m.row);
    }

    // ---- text --------------------------------------------------------------
    for (l, line) in &rows {
        for (at, n) in &line.hints {
            let x0 = line
                .galley
                .pos_from_cursor(CCursor::new(CharIndex(hint_index(line, *at))))
                .left();
            let x1 = line
                .galley
                .pos_from_cursor(CCursor::new(CharIndex(hint_index(line, *at) + n)))
                .left();
            let q = Rect::from_min_max(
                pos2(left + line.shift + x0 + 1.0, line.y + 2.0),
                pos2(left + line.shift + x1 - 1.0, line.y + m.row - 2.0),
            );
            painter.rect_filled(q, 4.0, p.hint_ground);
        }
        let y = line.y + (m.row - line.galley.size().y) / 2.0;
        painter.galley(pos2(left + line.shift, y), line.galley.clone(), p.text);
        if line.last && ed.folded.contains(l) {
            let x = left + line.width() + 6.0;
            let q = Rect::from_min_size(pos2(x, line.y + 3.0), vec2(cw * 3.0 + 6.0, m.row - 6.0));
            painter.rect_filled(q, 4.0, p.selected_idle);
            painter.text(
                q.center() - vec2(0.0, 2.0),
                Align2::CENTER_CENTER,
                "…",
                font.clone(),
                p.dim,
            );
            if ui.interact(q, id.with(("fold", l)), Sense::click()).clicked() {
                ed.toggle_fold(*l);
                return;
            }
        }
    }
    if ide.settings.show_whitespace {
        whitespace(&painter, ed, &rows, left, m.row, cw);
    }
    squiggles(&painter, ed, &rows, left, m.row);
    let told = if ide.settings.problems_at_line_end {
        line_end_problems(&painter, ed, &rows, left, m.row, cw, body.right() - 24.0, size)
    } else {
        Vec::new()
    };
    if ide.settings.line_authors
        && !main.has_selection()
        && !told.contains(&caret_line)
        && let (Some(b), Some((_, line))) = (ed.author(), rows.iter().find(|r| r.0 == caret_line && r.1.last))
    {
        let words = format!("{}, {}  ·  {}", b.author, git::ago(b.time), b.summary);
        let x = left + line.width() + cw * 5.0;
        let room = body.right() - 24.0 - x;
        if room > cw * 12.0 {
            let y = line.y + m.row / 2.0;
            widgets::text(
                &painter,
                pos2(x, y),
                Align2::LEFT_CENTER,
                &words,
                theme::ui(size - 1.0),
                p.faint,
                room,
            );
        }
    }

    // ---- carets ------------------------------------------------------------
    let since = ed.blink.elapsed().as_millis();
    let on = focused && (since / 530).is_multiple_of(2);
    if focused {
        ui.request_repaint_after(Duration::from_millis(530 - (since % 530) as u64));
    }
    for c in ed.carets.iter() {
        let (l, col) = ed.buffer.line_col(c.head);
        if let Some(q) = at(l, col, false).filter(|_| on || !focused) {
            let color = if focused { p.text } else { p.faint };
            painter.vline(q.x.round() + 0.5, q.y..=q.y + m.row, Stroke::new(1.6, color));
        }
    }
    let (l, col) = ed.buffer.line_col(main.head);
    let caret = at(l, col, false);
    if let (true, Some(q)) = (focused, caret) {
        ui.output_mut(|o| {
            o.ime = Some(egui::output::IMEOutput {
                purpose: egui::IMEPurpose::Normal,
                rect: body,
                cursor_rect: Rect::from_min_size(q, vec2(1.0, m.row)),
                should_interrupt_composition: false,
            });
        });
    }

    // ---- gutter ------------------------------------------------------------
    gutter_marks(ui, ed, ide, &rows, &m, body, caret_line);
    if !sticky.is_empty() {
        draw_sticky(ui, ed, &sticky, &m, body, left, id, ide.settings.line_numbers);
        // The sticky lines were coloured one by one; the screen's colours come back.
        color_tokens(ed, from, to);
    }

    // ---- mouse -------------------------------------------------------------
    let hit = |q: Pos2| -> Option<usize> {
        let row = (((q.y - m.text.top() + ed.scroll.y) / m.row).max(0.0) as usize).min(total - 1);
        let (l, k) = map.line_at(row);
        let start = map.starts(l).get(k).copied().unwrap_or(0);
        let col = match rows.iter().find(|r| r.0 == l && r.1.start == start) {
            Some((_, line)) => line.col(q.x - left),
            None => start,
        };
        Some(ed.buffer.pos(l, col))
    };
    let pointer = ui.input(|i| i.pointer.interact_pos());
    let hovered = ui
        .input(|i| i.pointer.hover_pos())
        .filter(|q| r.hovered() && q.x > m.text.left() - 4.0);
    if hovered.is_some() {
        let link = ui.input(|i| i.modifiers.command) && !r.dragged();
        ui.set_cursor_icon(if link {
            CursorIcon::PointingHand
        } else {
            CursorIcon::Text
        });
    }
    let target = pointer.and_then(hit);
    let over = hovered.and_then(|q| hit(q).map(|h| (h, q)));
    mouse(ui, ed, ide, &r, target, pointer, &m, body);

    // Over the letters of a long line, under the scroll bar; the plugins' corner buttons
    // sit on the same row, left of the counts.
    let corner_at: Option<Rect> = ui.data(|d| d.get_temp(Id::unique(("corner buttons", &ed.path, ed.view))));
    let covered = [counts_at, corner_at]
        .into_iter()
        .flatten()
        .map(|r| r.left())
        .reduce(f32::min);
    if let (Some(l), Some((row, ground))) = (covered, under) {
        let cover = Rect::from_min_max(pos2(l - 4.0, row.top()), pos2(body.right(), row.bottom()));
        ui.painter().rect_filled(cover, 0.0, ground);
    }
    let bar = scroll_bars(ui, ed, id, body, &m, &map, most, widest);
    corner(ui, ed, ide, body, bar);
    hover(ui, ed, ide, over, &rows, left, m.row);
    if let Some(q) = caret {
        popups(ui, ed, ide, q, m.row, cw, focused);
        if focused {
            for h in ide.editor_hooks.clone() {
                (h.overlay)(ui, ed, ide, q, m.row);
            }
        }
    }
    menu(&r, ed, ide);
}

/// Which blocks keep their first line at the top: those that began above the
/// screen and still go on below the lines they cover. `blocks` are first and
/// last lines; `top` is the first line on the screen. Outer blocks first.
pub fn sticky_lines(blocks: &[(usize, usize)], top: usize, most: usize) -> Vec<usize> {
    let mut out: Vec<usize> = Vec::new();
    loop {
        // Each sticky line hides one more line of the screen.
        let under = top + out.len();
        let next = blocks
            .iter()
            .filter(|(a, b)| *a < under && *b > under && !out.contains(a))
            .map(|(a, _)| *a)
            .min();
        match next {
            Some(a) if out.len() < most => out.push(a),
            _ => break,
        }
    }
    out.sort_unstable();
    out
}

/// The sticky lines, over the top of the text. Clicking one goes there.
#[allow(clippy::too_many_arguments)]
fn draw_sticky(ui: &Ui, ed: &mut Editor, sticky: &[usize], m: &Metrics, body: Rect, left: f32, id: Id, numbers: bool) {
    let p = theme::p();
    let top = body.top();
    let band = Rect::from_min_size(
        pos2(body.left(), top),
        vec2(body.width(), m.text.top() - top + sticky.len() as f32 * m.row),
    );
    ui.painter().rect_filled(band, 0.0, p.editor);
    let painter = ui.painter().with_clip_rect(band.intersect(ui.clip_rect()));
    // The code is cut where the gutter begins, as below the band.
    let text_clip = Rect::from_min_max(pos2(m.text.left() - 2.0, band.top()), band.max);
    let code = ui.painter().with_clip_rect(text_clip.intersect(ui.clip_rect()));
    let mut go = None;
    for (i, &l) in sticky.iter().enumerate() {
        let y = m.text.top() + i as f32 * m.row;
        let row = Rect::from_min_size(pos2(body.left(), y), vec2(body.width(), m.row));
        let r = ui.interact(row, id.with(("sticky", l)), Sense::click());
        if r.hovered() {
            painter.rect_filled(row, 0.0, p.hover);
            ui.set_cursor_icon(CursorIcon::PointingHand);
        }
        // Each line is coloured on its own, however far up its block began.
        color_tokens(ed, l, l);
        let starts = ed.rows.as_ref().map_or_else(|| vec![0], |r| r.starts(l));
        let Some(shown) = line(ui, ed, l, y, m, &starts, 0.0).into_iter().next() else {
            continue;
        };
        code.galley(
            pos2(left, y + (m.row - shown.galley.size().y) / 2.0),
            shown.galley.clone(),
            p.text,
        );
        if numbers {
            painter.text(
                pos2(body.left() + m.gutter - 28.0 - m.slot, y + m.row / 2.0),
                Align2::RIGHT_CENTER,
                (l + 1).to_string(),
                theme::mono(m.size),
                p.line_number,
            );
        }
        if r.clicked() {
            go = Some(l);
        }
    }
    // An edge and a short shade, so the band reads as lying over the code.
    ui.painter()
        .hline(band.x_range(), band.bottom() - 0.5, Stroke::new(1.0, p.edge));
    for i in 0..4u8 {
        let shade = egui::Color32::from_black_alpha((if p.dark { 60 } else { 18 }) / (i + 1));
        ui.painter().hline(
            band.x_range(),
            band.bottom() + 0.5 + f32::from(i),
            Stroke::new(1.0, shade),
        );
    }
    if let Some(l) = go {
        let at = ed.buffer.pos(l, 0);
        ed.go_to(at);
    }
}

/// The width long lines break at: the text area, less room for the scroll bar.
fn wrap_width(m: &Metrics, cw: f32) -> f32 {
    (m.text.width() - cw - 14.0).max(cw * 20.0)
}

/// Where every line is on screen, for a text width (`None` without wrapping). Made
/// again only when the text, the folds, the width, the font or the hints change.
/// When only the width changed, the line at the top stays at the top.
fn rows_of(ui: &Ui, ed: &mut Editor, width: Option<f32>, size: f32, row: f32) -> Arc<wrap::Rows> {
    let key = wrap::Key {
        version: ed.buffer.version(),
        hidden: ed.hidden(),
        width: width.map_or(0, |w| (w * 100.0) as u32).max(u32::from(width.is_some())),
        size: (size * 100.0) as u32,
        hints: if width.is_some() {
            (ed.hints_for, ed.colors_for, ed.hints.len() + ed.colors.len())
        } else {
            (None, None, 0)
        },
    };
    if let Some(r) = ed.rows.as_ref().filter(|r| r.key == key) {
        return r.clone();
    }
    let top = ed
        .rows
        .as_ref()
        .filter(|r| r.key.width != key.width)
        .map(|r| r.line_at((ed.scroll.y / row) as usize).0);
    let rows = Arc::new(match width {
        None => wrap::Rows::new(key, ed.buffer.len_lines(), |_| (Vec::new(), 0.0)),
        Some(w) => {
            let (code, small) = (theme::mono(size), theme::mono(size * 0.86));
            // What stands before a column of each line: hints and colour boxes.
            let mut before: HashMap<usize, Vec<(usize, String)>> = HashMap::new();
            let rope = ed.buffer.rope();
            for h in &ed.hints {
                let col = h.pos.at(&ed.buffer) - rope.line_to_char(h.pos.line);
                let label: String = h.label.trim().chars().take(40).collect();
                before.entry(h.pos.line).or_default().push((col, format!(" {label} ")));
            }
            for c in &ed.colors {
                let col = c.pos.at(&ed.buffer) - rope.line_to_char(c.pos.line);
                before.entry(c.pos.line).or_default().push((col, "■ ".into()));
            }
            ui.fonts_mut(|f| {
                let ascii: Vec<f32> = (0..128u8).map(|b| f.glyph_width(&code, char::from(b))).collect();
                let mut other: HashMap<char, f32> = HashMap::new();
                let hints: HashMap<usize, Vec<(usize, f32)>> = before
                    .into_iter()
                    .map(|(l, list)| {
                        let w = list
                            .into_iter()
                            .map(|(col, s)| (col, s.chars().map(|c| f.glyph_width(&small, c)).sum()))
                            .collect();
                        (l, w)
                    })
                    .collect();
                // The widest a character of plain text can be: a line surely shorter
                // than the width is not measured letter by letter.
                let widest = ascii[32..127].iter().copied().fold(0.0, f32::max);
                let tab = ascii[9];
                let rope = ed.buffer.rope();
                wrap::Rows::new(key, ed.buffer.len_lines(), |l| {
                    // Tabs and letters outside plain text are measured; the rest is at most `widest`.
                    let (mut most, mut plain) = (0.0, true);
                    for c in rope.line(l).chars() {
                        match c {
                            '\t' => most += tab,
                            '\n' | '\r' => {}
                            c if c.is_ascii() => most += widest,
                            _ => plain = false,
                        }
                    }
                    if plain && most <= w && !hints.contains_key(&l) {
                        return (Vec::new(), 0.0);
                    }
                    let text: String = ed.buffer.line_text(l).chars().take(MAX_LINE).collect();
                    let mut width_of = |c: char| match ascii.get(c as usize) {
                        Some(w) => *w,
                        None => *other.entry(c).or_insert_with(|| f.glyph_width(&code, c)),
                    };
                    let indent = wrap::indent(&text, w, &mut width_of);
                    let at = wrap::breaks(
                        &text,
                        w,
                        indent,
                        &mut width_of,
                        hints.get(&l).map_or(&[][..], Vec::as_slice),
                    );
                    (at, indent)
                })
            })
        }
    });
    if let Some((line, into)) = ed.keep_top.take() {
        ed.scroll.y = rows.row_of(line, 0) as f32 * row + into;
    } else if let Some(top) = top {
        ed.scroll.y = rows.row_of(top, 0) as f32 * row;
    }
    ed.rows = Some(rows.clone());
    rows
}

fn hint_index(line: &Line, at: usize) -> usize {
    at + line.hints.iter().filter(|h| h.0 < at).map(|h| h.1).sum::<usize>()
}

fn color_tokens(ed: &mut Editor, from: usize, to: usize) {
    let lexer = ed.language.as_ref().and_then(|l| l.lexer);
    if ed.syntax.is_none() && lexer.is_none() {
        return;
    }
    let rope = ed.buffer.rope();
    let start = rope.line_to_byte(from);
    let end = rope.line_to_byte((to + 1).min(rope.len_lines())).min(start + 400_000);
    let v = ed.buffer.version();
    if !ed.tokens.as_ref().is_some_and(|t| t.0 == v && t.1 == (start..end)) {
        // A lexer, when there is one, colours; a grammar beside it gives the outline.
        let tokens = match (&ed.syntax, lexer) {
            (Some(s), None) => s.tokens(rope, start..end),
            (_, Some(f)) => (from..=to.min(ed.buffer.len_lines() - 1))
                .flat_map(|l| {
                    let base = rope.line_to_byte(l);
                    let line = f(&ed.buffer.line_text(l)).into_iter();
                    line.map(move |(r, t)| (r.start + base..r.end + base, t))
                })
                .collect(),
            (None, None) => Vec::new(),
        };
        ed.tokens = Some((v, start..end, tokens));
    }
}

/// The rows of a line, beginning at `y`; `starts` are the columns its rows begin at.
fn line(ui: &Ui, ed: &Editor, l: usize, y: f32, m: &Metrics, starts: &[usize], indent: f32) -> Vec<Line> {
    let p = theme::p();
    let rope = ed.buffer.rope();
    let mut text = ed.buffer.line_text(l);
    if text.len() > MAX_LINE {
        text = text.chars().take(MAX_LINE).collect();
    }
    let base = rope.line_to_byte(l);
    let mut hints: Vec<(usize, String, Color32)> = Vec::new();
    for h in ed.hints.iter().filter(|h| h.pos.line == l) {
        let col = h.pos.at(&ed.buffer) - rope.line_to_char(l);
        let byte = text.char_indices().nth(col).map_or(text.len(), |c| c.0);
        let label: String = h.label.trim().chars().take(40).collect();
        hints.push((byte, format!(" {label} "), p.dim));
    }
    // The gutter shows the line's first colour and opens the picker: that one needs no
    // box beside it too. The others on the line keep theirs.
    let lang = ed.language_at(rope.line_to_char(l));
    let in_gutter = lang.and_then(|lang| {
        ed.color_finders
            .iter()
            .find_map(|f| (f.find)(lang.id, &text).into_iter().next().map(|found| found.0))
    });
    for c in ed.colors.iter().filter(|c| c.pos.line == l) {
        let col = c.pos.at(&ed.buffer) - rope.line_to_char(l);
        let byte = text.char_indices().nth(col).map_or(text.len(), |c| c.0);
        if in_gutter.as_ref().is_some_and(|r| r.contains(&byte)) {
            continue;
        }
        let [r, g, b, a] = c.rgba;
        // On the ground of the editor, as it will look when it lets light through.
        let c = theme::mix(p.editor, Color32::from_rgb(r, g, b), f32::from(a) / 255.0);
        hints.push((byte, "■ ".into(), c));
    }
    hints.sort_by_key(|h| h.0);
    let unused: Vec<_> = ed
        .all_problems()
        .filter(|d| d.unused && d.range.start.line <= l && l <= d.range.end.line)
        .map(|d| {
            let s = rope.char_to_byte(d.range.start.at(&ed.buffer)).saturating_sub(base);
            let e = rope.char_to_byte(d.range.end.at(&ed.buffer)).saturating_sub(base);
            s..e
        })
        .collect();
    let mut job = LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    let format = |t: Token, faded: bool| {
        let mut c = theme::token(t);
        if faded {
            c = theme::mix(c, p.editor, 0.45);
        }
        let mut f = TextFormat::simple(theme::mono(m.size), c);
        f.italics = t == Token::Emphasis;
        if t == Token::Link {
            f.underline = Stroke::new(1.0, c);
        }
        f
    };
    // Pieces between every change of colour, hint and faded part.
    let mut cuts: Vec<usize> = vec![0, text.len()];
    let tokens: &[_] = ed.tokens.as_ref().map(|t| t.2.as_slice()).unwrap_or_default();
    let first = tokens.partition_point(|t| t.0.end <= base);
    let mine: Vec<_> = tokens[first..]
        .iter()
        .take_while(|t| t.0.start < base + text.len())
        .collect();
    cuts.extend(mine.iter().map(|t| t.0.start.saturating_sub(base)));
    cuts.extend(hints.iter().map(|h| h.0));
    cuts.extend(unused.iter().flat_map(|u| [u.start, u.end]));
    // Where the next rows begin, in bytes.
    let breaks: Vec<usize> = starts
        .iter()
        .skip(1)
        .map(|&s| text.char_indices().nth(s).map_or(text.len(), |c| c.0))
        .collect();
    cuts.extend(&breaks);
    cuts.retain(|c| *c <= text.len() && text.is_char_boundary(*c));
    cuts.sort_unstable();
    cuts.dedup();
    let mut out = Vec::new();
    let mut placed = Vec::new();
    let (mut col, mut row_start, mut row_y) = (0, 0, y);
    let mut next_hint = hints.into_iter().peekable();
    for (i, &c) in cuts.iter().enumerate() {
        if c > 0 && breaks.contains(&c) {
            out.push(Line {
                galley: ui.painter().layout_job(std::mem::take(&mut job)),
                hints: std::mem::take(&mut placed),
                y: row_y,
                start: row_start,
                end: col,
                last: false,
                shift: if row_start == 0 { 0.0 } else { indent },
            });
            job.wrap.max_width = f32::INFINITY;
            (row_start, row_y) = (col, row_y + m.row);
        }
        while let Some((_, label, color)) = next_hint.next_if(|h| h.0 == c) {
            placed.push((col - row_start, label.chars().count()));
            let mut f = TextFormat::simple(theme::mono(m.size * 0.86), color);
            f.valign = egui::Align::Center;
            job.append(&label, 0.0, f);
        }
        let Some(&end) = cuts.get(i + 1) else { break };
        let t = mine
            .iter()
            .find(|t| t.0.start <= base + c && base + c < t.0.end)
            .map_or(Token::Text, |t| t.1);
        let piece = &text[c..end];
        col += piece.chars().count();
        theme::append_code(
            &mut job,
            piece,
            format(t, unused.iter().any(|u| u.contains(&c))),
            m.ligatures,
        );
    }
    if job.text.is_empty() {
        job.append("", 0.0, format(Token::Text, false));
    }
    out.push(Line {
        galley: ui.painter().layout_job(job),
        hints: placed,
        y: row_y,
        start: row_start,
        end: col,
        last: true,
        shift: if row_start == 0 { 0.0 } else { indent },
    });
    out
}

/// A faint dot for each space and an arrow for each tab, as WebStorm shows them.
fn whitespace(painter: &egui::Painter, ed: &Editor, rows: &[(usize, Line)], left: f32, row: f32, cw: f32) {
    let c = theme::mix(theme::p().editor, theme::p().faint, 0.7);
    let clip = painter.clip_rect();
    for (l, line) in rows {
        let y = line.y + row / 2.0;
        let text = ed.buffer.line_text(*l);
        for (i, ch) in text
            .chars()
            .take(MAX_LINE)
            .enumerate()
            .skip(line.start)
            .take(line.end - line.start)
        {
            if ch != ' ' && ch != '\t' {
                continue;
            }
            let (x0, x1) = (left + line.x(i, true), left + line.x(i + 1, false));
            if x1 < clip.left() {
                continue;
            }
            if x0 > clip.right() {
                break;
            }
            if ch == ' ' {
                painter.circle_filled(pos2((x0 + x1) / 2.0, y), (cw * 0.09).max(1.0), c);
            } else {
                let (a, b) = (x0 + cw * 0.25, (x1 - cw * 0.25).max(x0 + cw * 0.6));
                let s = Stroke::new(1.0, c);
                painter.hline(a..=b, y, s);
                painter.line_segment([pos2(b - cw * 0.3, y - cw * 0.3), pos2(b, y)], s);
                painter.line_segment([pos2(b - cw * 0.3, y + cw * 0.3), pos2(b, y)], s);
            }
        }
    }
}

fn guides(painter: &egui::Painter, ed: &Editor, rows: &[(usize, Line)], left: f32, cw: f32, row: f32) {
    let step = if ed.rules.indent == "\t" {
        4
    } else {
        ed.rules.indent.len().max(1)
    };
    let mut depth = 0;
    for (l, line) in rows {
        let text = ed.buffer.line_text(*l);
        let n: usize = text
            .chars()
            .take_while(|c| c.is_whitespace())
            .map(|c| if c == '\t' { 4 } else { 1 })
            .sum();
        // Empty lines keep the guides of the line above.
        if !text.trim().is_empty() {
            depth = n;
        }
        for i in (step..depth).step_by(step) {
            let x = (left + i as f32 * cw).round() + 0.5;
            painter.vline(x, line.y..=line.y + row, Stroke::new(1.0, theme::p().guide));
        }
    }
}

/// The worst error or warning of each line, written in its colour after the line's
/// end, as far as there is room. Gives the lines it wrote on.
#[allow(clippy::too_many_arguments)]
fn line_end_problems(
    painter: &egui::Painter,
    ed: &Editor,
    rows: &[(usize, Line)],
    left: f32,
    row: f32,
    cw: f32,
    right: f32,
    size: f32,
) -> Vec<usize> {
    let mut worst: std::collections::HashMap<usize, &daedalus_platform::lsp::Diagnostic> =
        std::collections::HashMap::new();
    for d in ed.all_problems().filter(|d| d.severity <= Severity::Warning) {
        let l = d.range.start.line;
        if worst.get(&l).is_none_or(|w| d.severity < w.severity) {
            worst.insert(l, d);
        }
    }
    let mut told = Vec::new();
    for (l, line) in rows.iter().filter(|r| r.1.last) {
        let Some(d) = worst.get(l) else { continue };
        let x = left + line.width() + cw * 4.0;
        let room = right - x;
        if room < cw * 8.0 {
            continue;
        }
        let words = d.message.lines().next().unwrap_or_default();
        widgets::text(
            painter,
            pos2(x, line.y + row / 2.0),
            Align2::LEFT_CENTER,
            words,
            theme::ui(size - 1.0),
            code::color(d.severity).gamma_multiply(0.8),
            room,
        );
        told.push(*l);
    }
    told
}

fn squiggles(painter: &egui::Painter, ed: &Editor, rows: &[(usize, Line)], left: f32, row: f32) {
    for d in ed
        .all_problems()
        .filter(|d| !d.unused || d.severity <= Severity::Warning)
    {
        if d.severity == Severity::Hint {
            continue;
        }
        for (l, line) in rows {
            if *l < d.range.start.line || *l > d.range.end.line {
                continue;
            }
            let base = ed.buffer.pos(*l, 0);
            let c0 = if *l == d.range.start.line {
                d.range.start.at(&ed.buffer) - base
            } else {
                // Not under the indentation.
                let text = ed.buffer.line_text(*l);
                text.chars().take_while(|c| c.is_whitespace()).count()
            };
            let c1 = if *l == d.range.end.line {
                d.range.end.at(&ed.buffer) - base
            } else {
                ed.buffer.line_len(*l)
            };
            // Only the part on this row of the line.
            if c1 < line.start || (!line.last && c0 >= line.end) {
                continue;
            }
            let (x0, mut x1) = (
                left + line.x(c0.max(line.start), true),
                left + line.x(c1.max(c0), false),
            );
            x1 = x1.max(x0 + 7.0);
            let y = line.y + row - 3.5;
            let mut pts = Vec::new();
            let mut x = x0;
            let mut up = false;
            while x <= x1 {
                pts.push(pos2(x, if up { y - 2.0 } else { y }));
                up = !up;
                x += 2.5;
            }
            painter.add(Shape::line(pts, Stroke::new(1.1, code::color(d.severity))));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn gutter_marks(
    ui: &mut Ui,
    ed: &mut Editor,
    ide: &mut Ide,
    rows: &[(usize, Line)],
    m: &Metrics,
    body: Rect,
    caret_line: usize,
) {
    let p = theme::p();
    let id = ui.scope_id().with("gutter");
    let gutter = Rect::from_min_max(body.min, pos2(m.text.left() - 4.0, body.bottom()));
    let r = ui.interact(gutter, id, Sense::click());
    let over = ui
        .input(|i| i.pointer.hover_pos())
        .filter(|q| gutter.contains(*q) && r.hovered());
    let fold_x = m.text.left() - 13.0;
    let mark_x = m.text.left() - 4.0;
    let can_debug = ide.registry.run_types.iter().any(|t| t.debugs());
    let mut fold = None;
    for (l, line) in rows {
        let c = pos2(body.left() + m.gutter - 28.0 - m.slot, line.y + m.row / 2.0);
        let on_line = over.is_some_and(|q| q.y >= line.y && q.y < line.y + m.row);
        let mark = if line.start == 0 {
            ed.test_marks
                .as_ref()
                .and_then(|t| t.1.iter().find(|t| t.line == *l))
                .cloned()
        } else {
            None
        };
        let mark_at = pos2(c.x + 12.0, c.y);
        let on_mark =
            mark.is_some() && over.is_some_and(|q| Rect::from_center_size(mark_at, vec2(18.0, m.row)).contains(q));
        // The run mark of a test written here.
        if let Some(mark) = &mark {
            let at = mark_at;
            let fresh = ide.tests.fresh(&ed.path, ed.buffer.version(), ed.buffer.is_dirty());
            let (icon, color) = match ide.tests.outcome_of(&ed.path, mark, fresh) {
                Some(Outcome::Failed) => ("test-failed", p.red),
                Some(Outcome::Passed) => ("test-passed", p.green),
                Some(Outcome::Skipped) => ("test-skipped", p.faint),
                None => ("run", p.green),
            };
            let size = if icon == "run" { 12.0 } else { 14.0 };
            icons::mono(
                ui.painter(),
                icon,
                at,
                size,
                if on_mark { color } else { color.gamma_multiply(0.85) },
            );
            if on_mark {
                ui.set_cursor_icon(egui::CursorIcon::PointingHand);
                let what = if mark.group && mark.name.is_empty() {
                    "Run the tests of this file".to_string()
                } else {
                    format!("Run '{}'", mark.name)
                };
                egui::Tooltip::always_open(
                    ui.ctx().clone(),
                    ui.layer_id(),
                    id.with(("test", *l)),
                    egui::PopupAnchor::Pointer,
                )
                .show(|ui| ui.label(what));
            }
            if on_mark && r.clicked() {
                ide.tests.queued.push(TestPick {
                    file: ed.path.clone(),
                    groups: mark.groups.clone(),
                    name: mark.name.clone(),
                    line: Some(mark.line),
                    group: mark.group,
                });
                ui.ctx().request_repaint();
            }
        }
        let breakpoint = ide.debug.has(&ed.path, *l);
        // A wrapped line has its number and marks on its first row; the change bar runs on all.
        if line.start > 0 {
        } else if breakpoint {
            ui.painter().circle_filled(c - vec2(5.0, 0.0), 6.0, p.red);
        } else if ide.bookmarks.iter().any(|b| b.1 == *l && b.0 == ed.path) {
            icons::mono(ui.painter(), "bookmark", c - vec2(5.0, 0.0), 14.0, p.link);
        } else if on_line && !on_mark && can_debug && over.is_some_and(|q| q.x < fold_x - 8.0) {
            ui.painter()
                .circle_filled(c - vec2(5.0, 0.0), 6.0, p.red.gamma_multiply(0.4));
        } else if ide.settings.line_numbers {
            let color = if *l == caret_line { p.text } else { p.line_number };
            ui.painter()
                .text(c, Align2::RIGHT_CENTER, (l + 1).to_string(), theme::mono(m.size), color);
        }
        let folding = line.start == 0 && ed.folds.contains_key(l) && (over.is_some() || ed.folded.contains(l));
        if line.start == 0 && !folding {
            swatch(ui, ed, ide, *l, pos2(fold_x, c.y));
        }
        if folding {
            let icon = if ed.folded.contains(l) {
                "chevron-right"
            } else {
                "chevron-down"
            };
            let near = on_line && over.is_some_and(|q| q.x >= fold_x - 8.0);
            icons::mono(
                ui.painter(),
                icon,
                pos2(fold_x, c.y),
                14.0,
                if near { p.text } else { p.faint },
            );
            if near && r.clicked() {
                fold = Some(*l);
            }
        }
        if let Some(k) = ed.marks.get(l) {
            let (color, y0, y1) = match k {
                LineMark::Added => (p.green, line.y, line.y + m.row),
                LineMark::Changed => (p.blue, line.y, line.y + m.row),
                LineMark::Removed => (p.faint, line.y - 2.0, line.y + 2.0),
            };
            ui.painter().rect_filled(
                Rect::from_min_max(pos2(mark_x - 1.0, y0), pos2(mark_x + 2.0, y1)),
                1.0,
                color,
            );
        }
        if line.start == 0
            && on_line
            && !on_mark
            && r.clicked()
            && over.is_some_and(|q| q.x < fold_x - 8.0)
            && can_debug
        {
            ide.debug.toggle(&ed.path, *l);
        }
    }
    if let Some(l) = fold {
        ed.toggle_fold(l);
    }
    let line = r
        .interact_pointer_pos()
        .and_then(|q| rows.iter().find(|(_, l)| q.y >= l.y && q.y < l.y + m.row))
        .map(|r| r.0);
    if r.secondary_clicked()
        && let Some(l) = line
    {
        ed.go_to(ed.buffer.pos(l, 0));
        ed.reveal = false;
    }
    r.context_menu(|ui| {
        let _ui = theme::on(theme::Surface::Ui);
        theme::restyle(ui);
        let l = ed.line();
        if widgets::menu_item(ui, "bookmark", "Toggle Bookmark", &ide.keys_of("bookmark"), true).clicked() {
            match ide.bookmarks.iter().position(|b| b.0 == ed.path && b.1 == l) {
                Some(i) => drop(ide.bookmarks.remove(i)),
                None => ide.bookmarks.push((ed.path.clone(), l)),
            }
            ui.close();
        }
        if can_debug && widgets::menu_item(ui, "", "Toggle Breakpoint", &ide.keys_of("breakpoint"), true).clicked() {
            ide.debug.toggle(&ed.path, l);
            ui.close();
        }
        if let Some((_, old)) = ed.hunk_at(l) {
            widgets::menu_line(ui);
            if widgets::menu_item(ui, "refresh", "Put Back the Committed Lines", "", true).clicked() {
                let s = ide.syntaxes.clone();
                ed.revert_hunk(l, &s);
                ui.close();
            }
            if !old.is_empty() && widgets::menu_item(ui, "copy", "Copy the Committed Lines", "", true).clicked() {
                ui.copy_text(old);
                ui.close();
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn mouse(
    ui: &Ui,
    ed: &mut Editor,
    ide: &mut Ide,
    r: &Response,
    target: Option<usize>,
    pointer: Option<Pos2>,
    m: &Metrics,
    body: Rect,
) {
    let Some(pos) = target else { return };
    let mods = ui.input(|i| i.modifiers);
    let in_text = pointer.is_some_and(|q| q.x > m.text.left() - 4.0 && q.x < body.right() - 10.0);
    if r.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed()) && in_text {
        r.request_focus();
        if mods.command {
            ed.moves(|_, c| *c = Carets::one(Caret::at(pos)));
            ed.reveal = false;
            code::jump(ide, ed);
        } else if mods.alt {
            ed.moves(|_, c| c.add(Caret::at(pos)));
        } else if mods.shift {
            ed.moves(|_, c| *c = Carets::one(Caret::select(c.primary().anchor, pos)));
        } else {
            ed.moves(|_, c| *c = Carets::one(Caret::at(pos)));
        }
        ed.reveal = false;
    }
    if r.double_clicked() && in_text {
        ed.moves(|b, c| {
            let w = ops::word_at(b, pos);
            let w = if w.is_empty() {
                pos..(pos + 1).min(b.rope().len_chars())
            } else {
                w
            };
            *c = Carets::one(Caret::select(w.start, w.end));
        });
        ed.reveal = false;
    } else if r.triple_clicked() && in_text {
        ed.moves(|b, c| {
            let l = b.line_col(pos).0;
            let end = if l + 1 < b.len_lines() {
                b.pos(l + 1, 0)
            } else {
                b.rope().len_chars()
            };
            *c = Carets::one(Caret::select(b.pos(l, 0), end));
        });
        ed.reveal = false;
    } else if r.dragged_by(egui::PointerButton::Primary) && !mods.command && r.has_focus() {
        let moved = ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO);
        let edge = pointer.map_or(0.0, |q| {
            if q.y < body.top() {
                q.y - body.top()
            } else if q.y > body.bottom() {
                q.y - body.bottom()
            } else {
                0.0
            }
        });
        if edge != 0.0 {
            ed.scroll.y += edge * 0.25;
            ui.request_repaint();
        }
        if moved || edge != 0.0 {
            let c = ed.carets.primary();
            ed.moves(|_, all| *all = Carets::one(Caret::select(c.anchor, pos)));
            ed.reveal = false;
        }
    }
    if r.secondary_clicked() && in_text && !ed.carets.iter().any(|c| c.range().contains(&pos)) {
        ed.moves(|_, c| *c = Carets::one(Caret::at(pos)));
        ed.reveal = false;
        r.request_focus();
    }
}

fn keyboard(ui: &Ui, ed: &mut Editor, ide: &mut Ide) {
    let s = ide.syntaxes.clone();
    ed.follow_settings(&ide.settings);
    let events = ui.input(|i| i.events.clone());
    let page = ed.page();
    for e in events {
        match e {
            Event::Text(t) if !t.is_empty() => {
                ed.fixes = None;
                ed.type_text(&t, &s);
                if let Some(ch) = ed.typed.take() {
                    code::typed(ide, ed, ch);
                }
            }
            Event::Ime(ImeEvent::Commit(t)) => ed.type_text(&t, &s),
            Event::Copy => ui.copy_text(ops::copy_text(&ed.buffer, &ed.carets)),
            Event::Cut => {
                let mut text = String::new();
                ed.edit(&s, |b, c, _| text = ops::cut(b, c));
                ui.copy_text(text);
            }
            Event::Paste(t) => ed.edit(&s, |b, c, _| ops::paste(b, c, &t)),
            Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => press(ed, ide, key, modifiers, page),
            _ => {}
        }
    }
}

fn press(ed: &mut Editor, ide: &mut Ide, key: Key, m: Modifiers, page: usize) {
    let s = ide.syntaxes.clone();
    if m.alt && !m.command {
        return;
    }
    if ed.fixes.is_some() {
        let n = ed.fixes.as_ref().map_or(0, Vec::len);
        match key {
            Key::ArrowDown if n > 0 => return ed.fix_at = (ed.fix_at + 1) % n,
            Key::ArrowUp if n > 0 => return ed.fix_at = (ed.fix_at + n - 1) % n,
            Key::Enter => {
                let f = ed.fixes.take().and_then(|f| f.into_iter().nth(ed.fix_at));
                if let Some(f) = f {
                    ide.jobs.post().send(move |ide| code::choose_fix(ide, &f.1));
                }
                return;
            }
            Key::Escape => return ed.fixes = None,
            _ => {}
        }
    }
    if let Some(c) = &mut ed.completing {
        let n = c.shown.len().max(1);
        match key {
            Key::ArrowDown => return c.at = (c.at + 1) % n,
            Key::ArrowUp => return c.at = (c.at + n - 1) % n,
            Key::PageDown => return c.at = (c.at + 8).min(n - 1),
            Key::PageUp => return c.at = c.at.saturating_sub(8),
            // An abbreviation typed whole is the template, not a word of the list.
            Key::Tab if !m.shift && ide.settings.tab_expands && ed.expand_template(&s, &ide.live_templates()) => {
                ed.completing = None;
                return;
            }
            // While a live template is filled in, Tab goes on to its next place;
            // Enter still takes the word from the list.
            Key::Tab if ed.stops.is_some() => {
                ed.completing = None;
                ed.next_stop(m.shift);
                return;
            }
            Key::Enter | Key::Tab if !m.shift => return code::accept(ide, ed),
            Key::Escape => return ed.completing = None,
            _ => {}
        }
    }
    let word = m.command;
    let go = |ed: &mut Editor, x: Motion| ed.moves(|b, c| ops::move_carets(b, c, x, m.shift));
    match key {
        Key::ArrowLeft => go(ed, if word { Motion::WordLeft } else { Motion::Left }),
        Key::ArrowRight => go(ed, if word { Motion::WordRight } else { Motion::Right }),
        Key::ArrowUp if word => ed.scroll.y -= 40.0,
        Key::ArrowDown if word => ed.scroll.y += 40.0,
        // With wrapped lines, up and down go by rows on the screen, as in WebStorm.
        Key::ArrowUp if move_rows(ed, -1, m.shift) => {}
        Key::ArrowDown if move_rows(ed, 1, m.shift) => {}
        Key::PageUp if move_rows(ed, -(page as isize), m.shift) => {}
        Key::PageDown if move_rows(ed, page as isize, m.shift) => {}
        Key::ArrowUp => go(ed, Motion::Up(1)),
        Key::ArrowDown => go(ed, Motion::Down(1)),
        Key::PageUp => go(ed, Motion::Up(page)),
        Key::PageDown => go(ed, Motion::Down(page)),
        Key::Home if word => go(ed, Motion::DocStart),
        Key::Home if ide.settings.smart_home => go(ed, Motion::LineStart),
        Key::Home => go(ed, Motion::LineFirst),
        Key::End => go(ed, if word { Motion::DocEnd } else { Motion::LineEnd }),
        Key::Enter if m.shift => {
            ed.moves(|b, c| ops::move_carets(b, c, Motion::LineEnd, false));
            ed.edit(&s, ops::newline);
        }
        Key::Enter => {
            ed.completing = None;
            ed.edit(&s, ops::newline);
        }
        Key::Tab if ed.next_stop(m.shift) => {}
        Key::Tab if m.shift => ed.edit(&s, ops::unindent),
        Key::Tab => {
            let expands = ide.settings.tab_expands;
            if !(expands && (ed.expand_template(&s, &ide.live_templates()) || ed.expand(&s))) {
                ed.edit(&s, ops::indent);
            }
        }
        Key::Backspace => {
            ed.edit(&s, |b, c, r| {
                if word {
                    ops::delete_word(b, c, true)
                } else {
                    ops::backspace(b, c, r)
                }
            });
            if let Some(mut c) = ed.completing.take() {
                let head = ed.carets.primary().head;
                if head > c.start {
                    code::rank(ed, &mut c);
                    ed.completing = (!c.shown.is_empty()).then_some(c);
                }
            }
        }
        Key::Delete => {
            ed.completing = None;
            ed.edit(&s, |b, c, _| {
                if word {
                    ops::delete_word(b, c, false)
                } else {
                    ops::delete(b, c)
                }
            });
        }
        Key::Escape => {
            if ed.stops.take().is_some() {
            } else if ed.hover.pinned {
                ed.hover = super::Hover::default();
            } else if ed.signature.take().is_some() {
            } else if ed.carets.count() > 1 || ed.carets.primary().has_selection() {
                ed.moves(|_, c| *c = Carets::one(Caret::at(c.primary().head)));
            } else {
                ed.find.open = false;
            }
        }
        _ => {}
    }
}

/// Moves the carets `by` rows on the screen, keeping their place in the row. Only
/// when lines wrap and the rows are those of this text; `false` leaves it to the
/// line motions.
fn move_rows(ed: &mut Editor, by: isize, select: bool) -> bool {
    let Some(map) = ed
        .rows
        .clone()
        .filter(|r| r.key.width > 0 && r.key.version == ed.buffer.version())
    else {
        return false;
    };
    ed.moves(|b, carets| {
        // The columns a later row of a line is moved in by: its indentation.
        let moved = |l: usize, k: usize| -> usize {
            if k == 0 || map.indent(l) == 0.0 {
                return 0;
            }
            let text = b.line_text(l);
            text.chars().take_while(|c| *c == ' ' || *c == '\t').count()
        };
        carets.map(|c| {
            let (l, col) = b.line_col(c.head);
            let row = map.row_of(l, col);
            let starts = map.starts(l);
            let k = row - map.row_of(l, 0);
            // The goal is where on the screen the caret is: its column in the row, plus the indent.
            let goal = c.goal.unwrap_or(col - starts[k] + moved(l, k));
            let to = row.saturating_add_signed(by).min(map.total() - 1);
            let (tl, k) = map.line_at(to);
            let ts = map.starts(tl);
            // Not past the row's end, or the caret would show on the next row.
            let end = ts.get(k + 1).map_or(b.line_len(tl), |n| n - 1);
            let head = b.pos(tl, (ts[k] + goal.saturating_sub(moved(tl, k))).min(end));
            Caret {
                anchor: if select { c.anchor } else { head },
                head,
                goal: Some(goal),
            }
        });
    });
    true
}

/// The bar at the right with the marks of problems. Returns its rectangle.
#[allow(clippy::too_many_arguments)]
fn scroll_bars(
    ui: &mut Ui,
    ed: &mut Editor,
    id: Id,
    body: Rect,
    m: &Metrics,
    map: &wrap::Rows,
    most: f32,
    widest: f32,
) -> Rect {
    let p = theme::p();
    let bar = Rect::from_min_max(pos2(body.right() - 12.0, body.top()), body.max);
    let total = most + m.text.height();
    let r = ui.interact(bar, id.with("bar"), Sense::click_and_drag());
    for d in ed.all_problems().filter(|d| d.severity <= Severity::Warning) {
        let row = map.row_of(d.range.start.line, 0);
        let y = bar.top() + (row as f32 / map.total() as f32) * bar.height();
        let q = Rect::from_min_size(pos2(bar.right() - 6.0, y), vec2(5.0, 2.5));
        ui.painter().rect_filled(q, 1.0, code::color(d.severity));
    }
    if most > 0.0 {
        let h = (m.text.height() / total * bar.height()).max(28.0);
        let y = bar.top() + ed.scroll.y / most * (bar.height() - h);
        if let Some(q) = r
            .interact_pointer_pos()
            .filter(|_| r.dragged() || r.is_pointer_button_down_on())
        {
            let t = (q.y - bar.top() - h / 2.0) / (bar.height() - h).max(1.0);
            ed.scroll.y = t.clamp(0.0, 1.0) * most;
            ed.scroll_to = None;
        }
        let strong = r.hovered() || r.dragged();
        if strong || ui.rect_contains_pointer(body) {
            let q = Rect::from_min_size(pos2(bar.right() - 9.0, y), vec2(6.0, h));
            ui.painter()
                .rect_filled(q, 3.0, p.scroll.gamma_multiply(if strong { 0.8 } else { 0.35 }));
        }
    }
    let over = widest + 60.0 - m.text.width();
    if over > 0.0 {
        let low = Rect::from_min_max(
            pos2(m.text.left(), body.bottom() - 10.0),
            pos2(bar.left(), body.bottom()),
        );
        let r = ui.interact(low, id.with("low"), Sense::click_and_drag());
        let w = (m.text.width() / (m.text.width() + over) * low.width()).max(28.0);
        let x = low.left() + (ed.scroll.x / over).min(1.0) * (low.width() - w);
        if r.dragged() {
            ed.scroll.x = (ed.scroll.x + r.drag_delta().x * over / (low.width() - w).max(1.0)).clamp(0.0, over);
        }
        if r.hovered() || r.dragged() {
            ui.painter().rect_filled(
                Rect::from_min_size(pos2(x, low.top() + 2.0), vec2(w, 6.0)),
                3.0,
                p.scroll.gamma_multiply(0.7),
            );
        }
    }
    bar
}

/// The buttons of plugins at the top right, while the mouse is near: as in WebStorm,
/// on the row of the problem counts and left of them, on the line's own ground.
fn corner(ui: &mut Ui, ed: &Editor, ide: &mut Ide, body: Rect, bar: Rect) {
    let at = Id::unique(("corner buttons", &ed.path, ed.view));
    let near = Rect::from_min_max(
        pos2(body.right() - 320.0, body.top()),
        pos2(body.right(), body.top() + 90.0),
    );
    let shown: Vec<_> = ide
        .corners
        .iter()
        .copied()
        .filter(|c| (c.shows)(ide, &ed.path))
        .collect();
    let pointer_near = ui.input(|i| i.pointer.hover_pos()).is_some_and(|q| near.contains(q));
    if shown.is_empty() || !pointer_near {
        ui.data_mut(|d| d.remove::<Rect>(at));
        return;
    }
    let counts: Option<Rect> = ui.data(|d| d.get_temp(Id::unique(("problem counts", &ed.path, ed.view))));
    let mut right = counts.map_or(bar.left() - 8.0, |c| c.left() - 2.0);
    let mut all: Option<Rect> = None;
    for c in shown {
        let w = (c.width)(ide);
        let q = Rect::from_min_size(pos2(right - w, body.top() + 2.0), vec2(w, 24.0));
        widgets::area(ui, ("corner", w as i32), q, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                (c.ui)(ui, ide, &ed.path);
            });
        });
        all = Some(all.map_or(q, |a| a.union(q)));
        right = q.left() - 4.0;
    }
    if let Some(a) = all {
        // The editor puts the line's ground behind them on its next frame.
        if ui.data(|d| d.get_temp::<Rect>(at)) != Some(a) {
            ui.ctx().request_repaint();
        }
        ui.data_mut(|d| d.insert_temp(at, a));
    }
}

fn hover(
    ui: &mut Ui,
    ed: &mut Editor,
    ide: &mut Ide,
    over: Option<(usize, Pos2)>,
    rows: &[(usize, Line)],
    left: f32,
    row: f32,
) {
    let id = Id::unique(("editor hover", &ed.path, ed.view));
    let inside = ui.memory(|m| m.area_rect(id)).is_some_and(|r| {
        ui.input(|i| i.pointer.hover_pos())
            .is_some_and(|q| r.expand(4.0).contains(q))
    });
    let shown = ed.hover.asked && (!ed.hover.text.is_empty() || !ed.problems_at(ed.hover.pos).is_empty());
    if ed.hover.pinned {
        let head = ed.carets.primary().head;
        let word = ops::word_at(&ed.buffer, head);
        let at = if word.is_empty() { head } else { word.start };
        if at != ed.hover.pos {
            ed.hover = super::Hover::default();
            return;
        }
    } else if !(inside && shown) {
        let Some((pos, q)) =
            // No hint while a menu is open: it would cover the menu.
            over.filter(|_| {
                ed.completing.is_none()
                    && ed.fixes.is_none()
                    && !ui.input(|i| i.pointer.any_down())
                    && !egui::Popup::is_any_open(ui.ctx())
            })
        else {
            ed.hover = super::Hover::default();
            return;
        };
        // Only over text, not in the empty space behind it.
        let (l, _) = ed.buffer.line_col(pos);
        let on_text = rows
            .iter()
            .find(|r| r.0 == l && q.y >= r.1.y && q.y <= r.1.y + row)
            .is_some_and(|(_, line)| q.x < left + line.width() + 2.0);
        let word = ops::word_at(&ed.buffer, pos);
        let pos = if word.is_empty() { pos } else { word.start };
        if !on_text || pos != ed.hover.pos || ed.hover.since.is_none() {
            ed.hover = super::Hover {
                pos,
                since: on_text.then(Instant::now),
                ..super::Hover::default()
            };
        }
    }
    let Some(since) = ed.hover.since else { return };
    if since.elapsed() < Duration::from_millis(420) {
        ui.request_repaint_after(Duration::from_millis(430));
        return;
    }
    if !ed.hover.asked {
        ed.hover.asked = true;
        let pos = ed.hover.pos;
        code::hover(ide, ed, pos);
        ed.hover.picture = ide.pictures.clone().iter().find_map(|f| f(ide, ed, pos));
    }
    let problems: Vec<_> = ed.problems_at(ed.hover.pos).into_iter().cloned().collect();
    let picture = ed.hover.picture.clone();
    if problems.is_empty() && ed.hover.text.is_empty() && picture.is_none() {
        return;
    }
    let (l, col) = ed.buffer.line_col(ed.hover.pos);
    let Some((_, line)) = rows.iter().find(|r| r.0 == l && r.1.holds(col)) else {
        return;
    };
    let at = pos2(left + line.x(col, true), line.y + row + 3.0);
    // Popups are in the interface's colours, whatever the code's are.
    let _ui = theme::on(theme::Surface::Ui);
    let p = theme::p();
    let text = ed.hover.text.clone();
    Area::new(id)
        .order(Order::Tooltip)
        .fixed_pos(at)
        .constrain(true)
        .show(ui.ctx(), |ui| {
            widgets::popup_frame().inner_margin(10).show(ui, |ui| {
                ui.set_max_width(560.0);
                for (i, d) in problems.iter().enumerate() {
                    if i > 0 {
                        ui.add_space(2.0);
                    }
                    ui.horizontal(|ui| {
                        let icon = if d.severity == Severity::Error {
                            "error"
                        } else {
                            "warning"
                        };
                        let (q, _) = ui.allocate_exact_size(vec2(16.0, 18.0), Sense::hover());
                        icons::color(ui.painter(), icon, q.center(), 16.0, code::color(d.severity));
                        ui.add(egui::Label::new(d.message.lines().take(8).collect::<Vec<_>>().join("\n")).wrap());
                    });
                }
                if !problems.is_empty() {
                    ui.horizontal(|ui| {
                        ui.add_space(24.0);
                        if widgets::link(ui, "Show fixes").clicked() {
                            let pos = ed.hover.pos;
                            ed.go_to(pos);
                            ide.jobs.post().send(code::fixes);
                            ed.hover = super::Hover::default();
                        }
                        ui.label(egui::RichText::new(ide.keys_of("fixes")).color(p.dim));
                    });
                }
                if let Some(file) = &picture {
                    if !problems.is_empty() {
                        ui.separator();
                    }
                    picture_of(ui, file);
                }
                if !text.is_empty() {
                    if !problems.is_empty() || picture.is_some() {
                        ui.separator();
                    }
                    egui::ScrollArea::vertical()
                        .max_height(280.0)
                        .min_scrolled_height(280.0)
                        .show(ui, |ui| markdown::show(ui, &text));
                }
            });
        });
}

/// A picture a file names, fitted in 240 points, with its name, width, height and size.
fn picture_of(ui: &mut Ui, file: &std::path::Path) {
    let p = theme::p();
    let ppp = ui.pixels_per_point();
    let shown = crate::picture::thumbnail(ui.ctx(), file, (240.0 * ppp).round() as u32);
    let mut about = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    match &shown {
        Some((t, (w, h))) => {
            let [tw, th] = t.resolution();
            let (r, _) = ui.allocate_exact_size(vec2(tw as f32 / ppp, th as f32 / ppp), Sense::hover());
            ui.painter().image(
                t.id(),
                r,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
            about.push_str(&format!(", {w}×{h}"));
        }
        None => {
            ui.label(egui::RichText::new("This picture cannot be shown.").color(p.dim));
        }
    }
    let bytes = std::fs::metadata(file).map(|m| m.len()).unwrap_or(0);
    if bytes >= 1024 * 1024 {
        about.push_str(&format!(", {:.1} MB", bytes as f64 / 1048576.0));
    } else {
        about.push_str(&format!(", {} KB", bytes.div_ceil(1024)));
    }
    ui.label(egui::RichText::new(about).font(theme::ui(12.0)).color(p.dim));
}

/// The swatch of the first colour written on a line, in the gutter; clicked, a picker
/// that writes the colour back as it was written.
fn swatch(ui: &mut Ui, ed: &mut Editor, ide: &mut Ide, l: usize, at: Pos2) {
    if ide.colors.is_empty() {
        return;
    }
    let start = ed.buffer.pos(l, 0);
    let Some(lang) = ed.language_at(start) else {
        return;
    };
    let text = ed.buffer.line_text(l);
    if text.len() > 2000 {
        return;
    }
    let found = ide
        .colors
        .iter()
        .enumerate()
        .find_map(|(i, f)| (f.find)(lang.id, &text).into_iter().next().map(|(r, c)| (i, r, c)));
    let Some((finder, range, color)) = found else { return };
    let p = theme::p();
    let r = Rect::from_center_size(at, vec2(11.0, 11.0));
    ui.painter().rect_filled(r, 2.0, color);
    ui.painter()
        .rect_stroke(r, 2.0, Stroke::new(1.0, p.edge), egui::StrokeKind::Outside);
    let id = Id::unique(("swatch", &ed.path, ed.view));
    let resp = ui
        .interact(r.expand(2.0), id.with(l), Sense::click())
        .on_hover_text("Choose a colour");
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Choose a colour"));
    // Open: the line and the place of the colour in it, as it is now.
    let open = ui.data(|d| d.get_temp::<(usize, usize, usize)>(id));
    if resp.clicked() {
        ui.data_mut(|d| d.insert_temp(id, (l, range.start, range.end)));
    }
    let Some((ol, from, to)) = open.filter(|o| o.0 == l) else {
        return;
    };
    let mut now = color;
    let _ui = theme::on(theme::Surface::Ui);
    let area = Area::new(id.with("picker"))
        .order(Order::Foreground)
        // Under the line, so the colour stays in sight as it is written.
        .fixed_pos(pos2(r.left(), r.bottom() + 8.0))
        .constrain(true)
        .show(ui.ctx(), |ui| {
            widgets::popup_frame().inner_margin(12).show(ui, |ui| {
                widgets::color_picker(ui, &mut now, true);
            });
        });
    let away = area.response.clicked_elsewhere() && !resp.clicked();
    if away || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        ui.data_mut(|d| d.remove::<(usize, usize, usize)>(id));
        return;
    }
    if now != color && to <= text.len() && text.is_char_boundary(from) && text.is_char_boundary(to) {
        let was = &text[from..to];
        let new = (ide.colors[finder].write)(was, now);
        // The finder counts bytes; the buffer counts characters.
        let at = ed.buffer.pos(ol, text[..from].chars().count());
        let end = at + was.chars().count();
        let syntaxes = ide.syntaxes.clone();
        // Dragging in the picker is one step of Undo, as typing is.
        ed.edit(&syntaxes, |b, c, _| {
            b.apply(vec![Edit::new(at..end, new.clone())], c, EditKind::Typing);
        });
        ui.data_mut(|d| d.insert_temp(id, (ol, from, from + new.len())));
    }
}

/// Completion, parameter info and fixes at the caret.
fn popups(ui: &mut Ui, ed: &mut Editor, ide: &mut Ide, caret: Pos2, row: f32, cw: f32, focused: bool) {
    let _ui = theme::on(theme::Surface::Ui);
    let p = theme::p();
    if !focused {
        ed.completing = None;
        ed.signature = None;
        return;
    }
    let screen = ui.ctx().content_rect();
    if let Some(s) = &ed.signature {
        let mut job = LayoutJob::default();
        for (i, ch) in s.label.chars().enumerate() {
            let on = s.active.as_ref().is_some_and(|a| a.contains(&i));
            job.append(
                ch.encode_utf8(&mut [0; 4]),
                0.0,
                TextFormat::simple(theme::mono(12.5), if on { p.link } else { p.dim }),
            );
        }
        job.wrap.max_width = 620.0;
        let at = caret - vec2(0.0, 6.0);
        Area::new(Id::unique(("signature", &ed.path, ed.view)))
            .order(Order::Foreground)
            .pivot(Align2::LEFT_BOTTOM)
            .fixed_pos(at)
            .show(ui.ctx(), |ui| {
                widgets::popup_frame().inner_margin(8).show(ui, |ui| ui.label(job));
            });
    }
    if ed.completing.is_some() {
        code::describe(ide, ed);
    }
    let mut accept = false;
    if let Some(c) = &mut ed.completing {
        const ROW: f32 = 25.0;
        let n = c.shown.len().min(11) as f32;
        let below = caret.y + row + 4.0 + n * ROW + 12.0 < screen.bottom();
        let x = caret.x - (ed.carets.primary().head - c.start.min(ed.carets.primary().head)) as f32 * cw - 34.0;
        let (at, pivot) = if below {
            (pos2(x, caret.y + row + 4.0), Align2::LEFT_TOP)
        } else {
            (pos2(x, caret.y - 4.0), Align2::LEFT_BOTTOM)
        };
        let width = 440.0;
        let area = Area::new(Id::unique(("completion", &ed.path, ed.view)))
            .order(Order::Foreground)
            .pivot(pivot)
            .fixed_pos(at)
            .constrain(true);
        let shown = area.show(ui.ctx(), |ui| {
            widgets::popup_frame()
                .inner_margin(egui::Margin::symmetric(0, 5))
                .show(ui, |ui| {
                    ui.set_width(width);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let typed = ed.buffer.slice(c.start..ed.carets.primary().head.max(c.start));
                    egui::ScrollArea::vertical()
                        .max_height(ROW * 11.0)
                        .min_scrolled_height(ROW * 11.0)
                        .show(ui, |ui| {
                            for i in 0..c.shown.len() {
                                let it = &c.items[c.shown[i]];
                                let (rect, r) = widgets::row(ui, ROW, i == c.at, &it.label);
                                if i == c.at && !ui.clip_rect().contains_rect(rect) {
                                    r.scroll_to_me(None);
                                }
                                let mid = rect.center().y;
                                icons::color(ui.painter(), it.kind, pos2(rect.left() + 21.0, mid), 16.0, p.dim);
                                let hits = daedalus_platform::text::search::fuzzy(&typed, &it.label)
                                    .map(|f| f.1)
                                    .unwrap_or_default();
                                let t = widgets::marked_text(
                                    ui.painter(),
                                    pos2(rect.left() + 36.0, mid),
                                    &it.label,
                                    &hits,
                                    &theme::mono(12.5),
                                    width - 60.0,
                                );
                                let room = rect.right() - 14.0 - t.right() - 16.0;
                                if room > 30.0 {
                                    widgets::text(
                                        ui.painter(),
                                        pos2(rect.right() - 14.0, mid),
                                        Align2::RIGHT_CENTER,
                                        it.detail.lines().next().unwrap_or_default(),
                                        theme::ui(12.0),
                                        p.dim,
                                        room,
                                    );
                                }
                                if it.deprecated {
                                    ui.painter().hline(t.x_range(), mid, Stroke::new(1.0, p.dim));
                                }
                                if r.clicked() {
                                    c.at = i;
                                    accept = true;
                                }
                            }
                        });
                });
        });
        let docs = c.docs.as_ref().map(|d| d.1.clone()).filter(|d| !d.trim().is_empty());
        let r = shown.response.rect;
        if let Some(d) = docs.filter(|_| r.right() + 340.0 < screen.right()) {
            Area::new(Id::unique(("completion docs", &ed.path, ed.view)))
                .order(Order::Foreground)
                .fixed_pos(pos2(r.right() + 4.0, r.top()))
                .show(ui.ctx(), |ui| {
                    widgets::popup_frame().inner_margin(10).show(ui, |ui| {
                        ui.set_width(310.0);
                        egui::ScrollArea::vertical()
                            .max_height(260.0)
                            .min_scrolled_height(260.0)
                            .show(ui, |ui| markdown::show(ui, &d));
                    });
                });
        }
    }
    if accept {
        code::accept(ide, ed);
    }
    if let Some(fixes) = &ed.fixes {
        let mut chosen = None;
        let at = pos2(caret.x, caret.y + row + 4.0);
        Area::new(Id::unique(("fixes", &ed.path, ed.view)))
            .order(Order::Foreground)
            .fixed_pos(at)
            .constrain(true)
            .show(ui.ctx(), |ui| {
                widgets::popup_frame()
                    .inner_margin(egui::Margin::symmetric(0, 5))
                    .show(ui, |ui| {
                        ui.set_width(380.0);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        if fixes.is_empty() {
                            ui.horizontal(|ui| {
                                ui.add_space(14.0);
                                ui.label(egui::RichText::new("Nothing to suggest here").color(p.dim));
                            });
                        }
                        for (i, (title, _)) in fixes.iter().enumerate().take(14) {
                            let (rect, r) = widgets::row(ui, 26.0, i == ed.fix_at, title);
                            icons::color(
                                ui.painter(),
                                "lightning",
                                pos2(rect.left() + 21.0, rect.center().y),
                                16.0,
                                p.yellow,
                            );
                            widgets::text(
                                ui.painter(),
                                pos2(rect.left() + 36.0, rect.center().y),
                                Align2::LEFT_CENTER,
                                title,
                                theme::ui(13.0),
                                p.text,
                                320.0,
                            );
                            if r.clicked() {
                                chosen = Some(fixes[i].1.clone());
                            }
                        }
                    });
            });
        if let Some(f) = chosen {
            ed.fixes = None;
            ide.jobs.post().send(move |ide| code::choose_fix(ide, &f));
        }
    }
}

fn menu(r: &Response, ed: &mut Editor, ide: &mut Ide) {
    r.context_menu(|ui| {
        let _ui = theme::on(theme::Surface::Ui);
        theme::restyle(ui);
        let act = |ui: &mut Ui, icon: &str, name: &str, id: &'static str| {
            if widgets::menu_item(ui, icon, name, &ide.keys_of(id), true).clicked() {
                // The editor is out of its tab now; the action needs it back.
                ide.jobs.post().send(move |ide| ide.run_action(id));
                ui.close();
            }
        };
        act(ui, "", "Go to Declaration", "definition");
        act(ui, "search", "Find Usages", "usages");
        act(ui, "", "Rename…", "rename");
        act(ui, "lightning", "Show Fixes", "fixes");
        widgets::menu_line(ui);
        act(ui, "", "Reformat Code", "format");
        act(ui, "", "Comment with Line Comment", "comment");
        widgets::menu_line(ui);
        let s = ide.syntaxes.clone();
        if widgets::menu_item(ui, "", "Cut", "Ctrl+X", true).clicked() {
            let mut text = String::new();
            ed.edit(&s, |b, c, _| text = ops::cut(b, c));
            ui.copy_text(text);
            ui.close();
        }
        if widgets::menu_item(ui, "copy", "Copy", "Ctrl+C", true).clicked() {
            ui.copy_text(ops::copy_text(&ed.buffer, &ed.carets));
            ui.close();
        }
        if widgets::menu_item(ui, "", "Paste", "Ctrl+V", true).clicked() {
            ui.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
            r.request_focus();
            ui.close();
        }
        widgets::menu_line(ui);
        if let Some(run) = ide.runs.for_file(&ed.path, ide)
            && widgets::menu_item(
                ui,
                "play",
                &format!("Run '{}'", run.name),
                &ide.keys_of("run-file"),
                ide.trusted,
            )
            .clicked()
        {
            ide.jobs
                .post()
                .send(move |ide| crate::run::start_temporary(ide, run, false));
            ui.close();
        }
        if widgets::menu_item(ui, "target", "Show in Project", "", true).clicked() {
            ide.reveal = Some(ed.path.clone());
            ide.show_window("project");
            ui.close();
        }
    });
}

fn find_bar(ui: &mut Ui, ed: &mut Editor, ide: &mut Ide, bar: Rect) {
    let p = theme::p();
    ui.painter().rect_filled(bar, 0.0, p.panel);
    ui.painter()
        .hline(bar.x_range(), bar.bottom() - 0.5, Stroke::new(1.0, p.line));
    let s = ide.syntaxes.clone();
    let id = Id::unique(("find", &ed.path, ed.view));
    widgets::area(ui, "find", bar.shrink2(vec2(10.0, 5.0)), |ui| {
        ui.spacing_mut().item_spacing = vec2(4.0, 6.0);
        ui.horizontal(|ui| {
            let r = widgets::field(ui, id, &mut ed.find.what, "Find", 300.0);
            if std::mem::take(&mut ed.find.focus) {
                r.request_focus();
                if let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), id) {
                    let all = egui::text::CCursorRange::two(
                        CCursor::new(CharIndex(0)),
                        CCursor::new(CharIndex(ed.find.what.chars().count())),
                    );
                    st.cursor.set_char_range(Some(all));
                    egui::TextEdit::store_state(ui.ctx(), id, st);
                }
            }
            if r.changed() {
                let start = ed.carets.primary().range().start;
                ed.carets = Carets::one(Caret::at(start));
                ed.find_next(false);
            }
            if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                ed.find_next(ui.input(|i| i.modifiers.shift));
                r.request_focus();
            }
            for (on, name, tip) in [
                (&mut ed.find.options.case, "Aa", "Match case"),
                (&mut ed.find.options.words, "W", "Whole words"),
            ] {
                let (q, r) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
                if *on || r.hovered() {
                    ui.painter().rect_filled(q, 6.0, if *on { p.selected } else { p.hover });
                }
                ui.painter().text(
                    q.center(),
                    Align2::CENTER_CENTER,
                    name,
                    theme::medium(13.0),
                    if *on { p.text } else { p.dim },
                );
                if r.on_hover_text(tip).clicked() {
                    *on = !*on;
                }
            }
            let n = ed.find.hits.len();
            let here = ed.find.hits.iter().position(|h| *h == ed.carets.primary().range());
            let text = match (ed.find.what.is_empty(), n, here) {
                (true, ..) => String::new(),
                (_, 0, _) => "No results".into(),
                (_, n, Some(i)) => format!("{} of {n}", i + 1),
                (_, n, None) => format!("{n} results"),
            };
            let color = if n == 0 { p.red } else { p.dim };
            ui.add_sized(
                vec2(84.0, 26.0),
                egui::Label::new(egui::RichText::new(text).color(color)),
            );
            if widgets::icon_button(ui, "chevron-up", "Previous", false).clicked() {
                ed.find_next(true);
            }
            if widgets::icon_button(ui, "chevron-down", "Next", false).clicked() {
                ed.find_next(false);
            }
            if widgets::icon_button(ui, "close", "Close", false).clicked() {
                ed.find.open = false;
                ide.focus_editor = true;
            }
        });
        if ed.find.replacing {
            ui.horizontal(|ui| {
                widgets::field(ui, id.with("with"), &mut ed.find.with, "Replace with", 300.0);
                if widgets::button(ui, "Replace", widgets::Look::Plain).clicked() {
                    ed.replace_one(&s);
                }
                if widgets::button(ui, "Replace All", widgets::Look::Plain).clicked() {
                    ed.replace_all(&s);
                }
            });
        }
    });
    if ui.input(|i| i.key_pressed(Key::Escape)) && ui.memory(|m| m.has_focus(id) || m.has_focus(id.with("with"))) {
        ed.find.open = false;
        ide.focus_editor = true;
    }
}

/// Whether the editor's file is one of tests a plugin runs: asked once, by its name.
fn testable(ide: &Ide, ed: &mut Editor) -> bool {
    if let Some(t) = ed.testable {
        return t;
    }
    let t = ide
        .project
        .as_ref()
        .zip(ide.runs.for_file(&ed.path, ide))
        .is_some_and(|(p, c)| ide.registry.run_type(&c.kind).is_some_and(|k| k.tests(&c, p)));
    ed.testable = Some(t);
    t
}

/// The tests written in the file, found again when it changed.
fn test_marks(ide: &Ide, ed: &mut Editor) {
    let version = ed.buffer.version();
    if ed.test_marks.as_ref().is_some_and(|t| t.0 == version) {
        return;
    }
    let Some(project) = ide.project.as_ref() else { return };
    let text = ed.buffer.rope().to_string();
    let marks = ide
        .registry
        .run_types
        .iter()
        .map(|k| k.tests_in(project, &ed.path, &text))
        .find(|m| !m.is_empty())
        .unwrap_or_default();
    ed.test_marks = Some((version, marks));
}

#[cfg(test)]
mod tests {
    use super::sticky_lines;

    #[test]
    fn the_blocks_around_the_top_stay_in_sight() {
        // class 0..=40 { fn 5..=20 { if 8..=12 } fn 22..=39 }
        let blocks = [(0, 40), (5, 20), (8, 12), (22, 39)];
        assert_eq!(sticky_lines(&blocks, 0, 3), Vec::<usize>::new());
        assert_eq!(sticky_lines(&blocks, 3, 3), [0]);
        assert_eq!(sticky_lines(&blocks, 6, 3), [0, 5]);
        // Two sticky lines cover lines 7 and 8, so the block begun on line 8 sticks too.
        assert_eq!(sticky_lines(&blocks, 7, 3), [0, 5, 8]);
        assert_eq!(sticky_lines(&blocks, 9, 3), [0, 5, 8]);
        // Near its end a block lets go, so its last lines can be read.
        assert_eq!(sticky_lines(&blocks, 19, 3), [0]);
        assert_eq!(sticky_lines(&blocks, 25, 3), [0, 22]);
        assert_eq!(sticky_lines(&blocks, 9, 1), [0]);
    }
}
