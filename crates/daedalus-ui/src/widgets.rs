//! The small parts every window is made of.

use egui::emath::GuiRounding as _;
use egui::{
    Align2, Color32, CursorIcon, FontId, Frame, Id, Key, Margin, Painter, Pos2, Rect, Response, Role, Sense, Stroke,
    StrokeKind, TextEdit, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2,
};

use crate::{icons, theme};

/// A child area with exact bounds that nothing is drawn outside of.
pub fn area<R>(
    ui: &mut Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    rect: Rect,
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    ui.scope_builder(UiBuilder::new().id_salt(id).max_rect(rect), |ui| {
        ui.set_clip_rect(rect.intersect(ui.clip_rect()));
        add(ui)
    })
    .inner
}

/// Text on one line, cut with "…" if it is wider than `width`. Returns its rectangle.
pub fn text(p: &Painter, at: Pos2, align: Align2, s: &str, font: FontId, color: Color32, width: f32) -> Rect {
    let mut job = egui::text::LayoutJob::simple_singleline(s.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    let g = p.layout_job(job);
    let r = align.anchor_size(at, g.size());
    p.galley(r.min, g, color);
    r
}

pub fn focus_ring(ui: &Ui, r: &Response, rect: Rect, round: f32) {
    if r.has_focus() {
        ui.painter()
            .rect_stroke(rect, round, Stroke::new(1.5, theme::p().focus), StrokeKind::Inside);
    }
}

/// A square button with only an icon. `tip` is its name.
pub fn icon_button(ui: &mut Ui, icon: &str, tip: &str, selected: bool) -> Response {
    icon_button_sized(ui, icon, tip, selected, 26.0, None)
}

pub fn icon_button_sized(
    ui: &mut Ui,
    icon: &str,
    tip: &str,
    selected: bool,
    side: f32,
    color: Option<Color32>,
) -> Response {
    let (rect, r) = ui.allocate_exact_size(Vec2::splat(side), Sense::click());
    let p = theme::p();
    let on = ui.is_enabled();
    if on && (selected || r.hovered()) {
        let fill = if r.is_pointer_button_down_on() || (selected && r.hovered()) {
            p.pressed
        } else if selected {
            p.selected_idle
        } else {
            p.hover
        };
        ui.painter().rect_filled(rect, 6.0, fill);
    }
    let c = if on {
        color.unwrap_or(p.text)
    } else {
        p.faint.gamma_multiply(0.7)
    };
    icons::mono(ui.painter(), icon, rect.center(), 16.0, c);
    focus_ring(ui, &r, rect, 6.0);
    r.widget_info(|| WidgetInfo::selected(Role::Button, on, selected, tip));
    if tip.is_empty() { r } else { r.on_hover_text(tip) }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Main,
    Plain,
    Danger,
}

pub fn button(ui: &mut Ui, label: &str, look: Look) -> Response {
    let p = theme::p();
    let g = ui.painter().layout_no_wrap(label.to_owned(), theme::ui(13.0), p.text);
    let size = vec2((g.size().x + 28.0).max(72.0), 28.0);
    let (rect, r) = ui.allocate_exact_size(size, Sense::click());
    let on = ui.is_enabled();
    let (mut fill, edge, ink) = match look {
        // The one main action of a dialog is filled with the product's colour.
        Look::Main => (p.accent, p.accent, p.on_accent),
        Look::Danger => (p.red, p.red, if p.dark { theme::INK } else { Color32::WHITE }),
        Look::Plain => (Color32::TRANSPARENT, p.field_edge, p.text),
    };
    if r.hovered() && on {
        fill = if look == Look::Plain {
            p.hover
        } else {
            theme::mix(fill, p.text, 0.12)
        };
    }
    let fade = |c: Color32| if on { c } else { c.gamma_multiply(0.45) };
    // A main button that cannot be used yet is quiet, but its words stay readable.
    let (fill, edge, ink, fade): (Color32, Color32, Color32, &dyn Fn(Color32) -> Color32) = if !on && look == Look::Main
    {
        (p.hover, p.hover, p.dim, &|c| c)
    } else {
        (fill, edge, ink, &fade)
    };
    ui.painter().rect(
        rect,
        theme::R_PILL,
        fade(fill),
        Stroke::new(1.0, fade(edge)),
        StrokeKind::Inside,
    );
    if r.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(2.0),
            theme::R_FIELD + 2.0,
            Stroke::new(2.0, p.focus.gamma_multiply(0.6)),
            StrokeKind::Inside,
        );
    }
    let at = rect.center() - g.size() / 2.0;
    ui.painter().galley_with_override_text_color(at, g, fade(ink));
    r.widget_info(|| WidgetInfo::labeled(Role::Button, on, label));
    r
}

/// Words that do something.
pub fn link(ui: &mut Ui, label: &str) -> Response {
    let g = ui
        .painter()
        .layout_no_wrap(label.to_owned(), theme::ui(13.0), theme::p().link);
    let (rect, r) = ui.allocate_exact_size(g.size(), Sense::click());
    if r.hovered() || r.has_focus() {
        let y = rect.bottom() - 1.0;
        ui.painter().hline(rect.x_range(), y, Stroke::new(1.0, theme::p().link));
    }
    ui.painter().galley(rect.min, g, theme::p().link);
    r.widget_info(|| WidgetInfo::labeled(Role::Link, true, label));
    r.on_hover_cursor(CursorIcon::PointingHand)
}

/// A one-line text field.
pub fn field(ui: &mut Ui, id: Id, value: &mut String, hint: &str, width: f32) -> Response {
    line(ui, id, value, hint, width, false)
}

/// A field of several lines, in the code font, framed as the one-line fields are.
pub fn code_field(ui: &mut Ui, id: Id, value: &mut String, hint: &str, width: f32, rows: usize) -> Response {
    let p = theme::p();
    let focused = ui.memory(|m| m.has_focus(id));
    let edge = if focused {
        Stroke::new(1.5, p.focus)
    } else {
        Stroke::new(1.0, p.field_edge)
    };
    let frame = Frame::new()
        .fill(p.field)
        .stroke(edge)
        .corner_radius(theme::R_FIELD)
        .inner_margin(Margin::symmetric(8, 6));
    // Each sign on its own, as in the editor without ligatures: `--yes` is two hyphens.
    let mut layouter = |ui: &Ui, text: &dyn egui::TextBuffer, wrap: f32| {
        let mut job = egui::text::LayoutJob::default();
        let format = egui::TextFormat::simple(theme::mono(12.0), p.text);
        theme::append_code(&mut job, text.as_str(), format, false);
        job.wrap.max_width = wrap;
        ui.fonts_mut(|f| f.layout_job(job))
    };
    TextEdit::multiline(value)
        .id(id)
        .font(theme::mono(12.0))
        .hint_text(egui::RichText::new(hint).color(p.faint).font(theme::ui(12.5)))
        .desired_rows(rows)
        .desired_width(width - 16.0)
        .frame(frame)
        .layouter(&mut layouter)
        .show(ui)
        .response
        .response
}

/// A field that shows dots instead of what is typed.
pub fn secret(ui: &mut Ui, id: Id, value: &mut String, hint: &str, width: f32) -> Response {
    line(ui, id, value, hint, width, true)
}

fn line(ui: &mut Ui, id: Id, value: &mut String, hint: &str, width: f32, hidden: bool) -> Response {
    let p = theme::p();
    let focused = ui.memory(|m| m.has_focus(id));
    let edge = if focused {
        Stroke::new(1.5, p.focus)
    } else {
        Stroke::new(1.0, p.field_edge)
    };
    let frame = Frame::new()
        .fill(p.field)
        .stroke(edge)
        .corner_radius(theme::R_FIELD)
        .inner_margin(Margin::symmetric(8, 5));
    TextEdit::singleline(value)
        .id(id)
        .password(hidden)
        .hint_text(egui::RichText::new(hint).color(p.faint))
        .desired_width(width - 16.0)
        .frame(frame)
        .show(ui)
        .response
        .response
}

/// The words of a search over settings: labels that have them are marked, as in WebStorm.
pub fn set_found_words(ui: &Ui, words: &str) {
    ui.data_mut(|d| d.insert_temp(found_id(), words.to_lowercase()));
}

fn found_id() -> egui::Id {
    egui::Id::unique("settings found words")
}

/// Marks, under `label` drawn at `at`, the words of the search. `under` is a shape added
/// before the text, so the mark goes beneath it.
pub fn mark_found(ui: &Ui, under: egui::layers::ShapeIdx, label: &str, at: egui::Pos2, font: &egui::FontId) {
    let words: String = ui.data(|d| d.get_temp(found_id()).unwrap_or_default());
    if words.is_empty() {
        return;
    }
    // Lower case keeps the places of letters in the words of these labels.
    let lower = label.to_lowercase();
    let (Some(start), true) = (lower.find(&words), lower.len() == label.len()) else {
        return;
    };
    let p = theme::p();
    let width = |s: &str| ui.painter().layout_no_wrap(s.to_owned(), font.clone(), p.text).size();
    let before = width(&label[..start]);
    let found = width(&label[start..start + words.len()]);
    let r = Rect::from_min_size(pos2(at.x + before.x, at.y), vec2(found.x, found.y.max(before.y)));
    ui.painter()
        .set(under, egui::Shape::rect_filled(r.expand2(vec2(1.0, 0.0)), 2.0, p.found));
}

pub fn check(ui: &mut Ui, on: &mut bool, label: &str) -> Response {
    let p = theme::p();
    let g = ui.painter().layout_no_wrap(label.to_owned(), theme::ui(13.0), p.text);
    let under = ui.painter().add(egui::Shape::Noop);
    let (rect, mut r) = ui.allocate_exact_size(vec2(g.size().x + 24.0, 24.0), Sense::click());
    if r.clicked() {
        *on = !*on;
        r.mark_changed();
    }
    let b = Rect::from_center_size(pos2(rect.left() + 8.0, rect.center().y), Vec2::splat(16.0));
    check_box(ui.painter(), b, *on);
    if r.has_focus() {
        ui.painter()
            .rect_stroke(b.expand(2.0), 5.0, Stroke::new(1.5, p.focus), StrokeKind::Inside);
    }
    let at = pos2(rect.left() + 24.0, rect.center().y - g.size().y / 2.0);
    if r.gained_focus() {
        r.scroll_to_me(None);
    }
    mark_found(ui, under, label, at, &theme::ui(13.0));
    ui.painter().galley(at, g, p.text);
    r.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, *on, label));
    r
}

pub fn check_box(painter: &Painter, b: Rect, on: bool) {
    let p = theme::p();
    if on {
        painter.rect_filled(b, 4.0, p.accent);
        icons::mono(painter, "check", b.center(), 14.0, p.on_accent);
    } else {
        painter.rect(b, 4.0, p.field, Stroke::new(1.0, p.field_edge), StrokeKind::Inside);
    }
}

/// One line of a list: the whole width, hovered and selected.
/// A height as whole pixels. Rows of a list that are not, such as 25 points at 90 %
/// (22.5 pixels), are 22 and 23 pixels apart, and the pattern shakes as they scroll.
pub fn whole(ui: &Ui, height: f32) -> f32 {
    let ppp = ui.pixels_per_point();
    (height * ppp).round().max(1.0) / ppp
}

pub fn row(ui: &mut Ui, height: f32, selected: bool, label: &str) -> (Rect, Response) {
    let height = whole(ui, height);
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    row_ground(ui, rect, &r, selected);
    r.widget_info(|| WidgetInfo::selected(Role::ListBoxOption, true, selected, label));
    (rect, r)
}

pub fn row_ground(ui: &Ui, rect: Rect, r: &Response, selected: bool) {
    let p = theme::p();
    let in_ = rect.shrink2(vec2(6.0, 0.0));
    if selected {
        ui.painter().rect_filled(in_, 5.0, p.selected);
    } else if r.hovered() || r.context_menu_opened() {
        ui.painter().rect_filled(in_, 5.0, p.hover);
    }
    focus_ring(ui, r, in_, 5.0);
}

/// A line in a menu.
pub fn menu_item(ui: &mut Ui, icon: &str, label: &str, keys: &str, on: bool) -> Response {
    let p = theme::p();
    let font = theme::ui(13.0);
    let w = |s: &str| {
        ui.painter()
            .layout_no_wrap(s.to_owned(), theme::ui(13.0), p.text)
            .size()
            .x
    };
    let need = 30.0 + w(label) + if keys.is_empty() { 14.0 } else { w(keys) + 44.0 };
    let width = need.max(ui.available_width().min(330.0)).max(200.0);
    ui.add_enabled_ui(on, |ui| {
        let (rect, r) = ui.allocate_exact_size(vec2(width, 26.0), Sense::click());
        if (r.hovered() || r.has_focus()) && on {
            ui.painter().rect_filled(rect, 5.0, p.selected);
        }
        let c = if on { p.text } else { p.faint };
        if !icon.is_empty() {
            icons::color(
                ui.painter(),
                icon,
                pos2(rect.left() + 15.0, rect.center().y),
                16.0,
                if on { p.dim } else { p.faint },
            );
        }
        ui.painter().text(
            pos2(rect.left() + 30.0, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            font.clone(),
            c,
        );
        if !keys.is_empty() {
            ui.painter().text(
                pos2(rect.right() - 10.0, rect.center().y),
                Align2::RIGHT_CENTER,
                keys,
                font,
                p.dim,
            );
        }
        r.widget_info(|| WidgetInfo::labeled(Role::Button, on, label));
        r
    })
    .inner
}

pub fn menu_line(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width().min(200.0), 9.0), Sense::hover());
    let r = ui.min_rect().x_range();
    ui.painter()
        .hline(r, rect.center().y, Stroke::new(1.0, theme::p().edge));
}

pub fn popup_frame() -> Frame {
    let p = theme::p();
    Frame::new()
        .fill(p.popup)
        .stroke(Stroke::new(1.0, p.edge))
        .corner_radius(8)
        .inner_margin(Margin::same(6))
        .shadow(egui::Shadow {
            offset: [0, 6],
            blur: 22,
            spread: 0,
            color: Color32::from_black_alpha(if p.dark { 110 } else { 45 }),
        })
}

/// An empty place: what will be here, and how to begin.
/// Says why an area is empty.
pub fn empty(ui: &mut Ui, title: &str, hint: &str) {
    empty_words(ui, title, hint);
}

/// The words of an empty area. Returns where they end.
fn empty_words(ui: &mut Ui, title: &str, hint: &str) -> f32 {
    let p = theme::p();
    let r = ui.available_rect_before_wrap();
    let c = pos2(r.center().x, r.top() + (r.height() * 0.38).min(150.0));
    text(
        ui.painter(),
        c,
        Align2::CENTER_CENTER,
        title,
        theme::ui(13.0),
        p.dim,
        r.width() - 24.0,
    );
    if !hint.is_empty() {
        let mut job =
            egui::text::LayoutJob::simple(hint.to_owned(), theme::ui(12.0), p.faint, (r.width() - 32.0).max(40.0));
        job.halign = egui::Align::Center;
        let g = ui.painter().layout_job(job);
        let bottom = c.y + 16.0 + g.size().y;
        ui.painter().galley(c + vec2(0.0, 16.0), g, p.faint);
        return bottom;
    }
    c.y + 8.0
}

/// An empty area with the one thing to do in it, right under its words.
pub fn empty_action(ui: &mut Ui, title: &str, hint: &str, label: &str) -> bool {
    let r = ui.available_rect_before_wrap();
    let bottom = empty_words(ui, title, hint);
    let p = theme::p();
    let w = ui
        .painter()
        .layout_no_wrap(label.to_owned(), theme::medium(13.0), p.text)
        .size()
        .x;
    let place = Rect::from_center_size(pos2(r.center().x, bottom + 30.0), vec2((w + 28.0).max(72.0), 28.0));
    ui.scope_builder(egui::UiBuilder::new().max_rect(place), |ui| {
        button(ui, label, Look::Main).clicked()
    })
    .inner
}

/// A border that can be dragged. `size` belongs to the area after it, or
/// before it if `before`.
pub fn splitter(
    ui: &mut Ui,
    id: &str,
    rect: Rect,
    vertical: bool,
    before: bool,
    size: &mut f32,
    limits: std::ops::RangeInclusive<f32>,
) {
    let grab = if vertical {
        rect.expand2(vec2(3.0, 0.0))
    } else {
        rect.expand2(vec2(0.0, 3.0))
    };
    let r = ui.interact(grab, ui.scope_id().with(id), Sense::drag());
    let p = theme::p();
    if r.hovered() || r.dragged() {
        ui.set_cursor_icon(if vertical {
            CursorIcon::ResizeHorizontal
        } else {
            CursorIcon::ResizeVertical
        });
        ui.painter().rect_filled(rect.expand(0.5), 0.0, p.accent);
    }
    // The edge stays where the pointer holds it: from the pointer and where it took
    // hold, not from movements added up, which lose it once a limit stops the edge.
    // Sizes are whole pixels, so what is beside the edge moves by whole pixels.
    let along = |q: Pos2| if vertical { q.x } else { q.y };
    let edge = along(rect.center());
    let held = r.id.with("held");
    if r.drag_started()
        && let Some(q) = r.interact_pointer_pos()
    {
        let (from, at) = (along(q) - edge, *size);
        ui.data_mut(|d| d.insert_temp(held, (from, at, edge)));
    }
    if r.dragged()
        && let (Some(q), Some((from, at, edge_then))) = (
            r.interact_pointer_pos(),
            ui.data(|d| d.get_temp::<(f32, f32, f32)>(held)),
        )
    {
        let d = along(q) - from - edge_then;
        let ppp = ui.pixels_per_point();
        let wanted = at + if before { d } else { -d };
        *size = wanted
            .clamp(*limits.start(), (*limits.end()).max(*limits.start()))
            .round_to_pixels(ppp);
    }
    if r.drag_stopped() {
        ui.data_mut(|d| d.remove::<(f32, f32, f32)>(held));
    }
}

/// Up, down, Enter and Escape for a list below a text field.
pub fn list_keys(ui: &Ui, at: &mut usize, len: usize) -> (bool, bool) {
    let hit = |k: Key| ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, k));
    if len > 0 {
        if hit(Key::ArrowDown) {
            *at = (*at + 1) % len;
        }
        if hit(Key::ArrowUp) {
            *at = (*at + len - 1) % len;
        }
        if hit(Key::PageDown) {
            *at = (*at + 10).min(len - 1);
        }
        if hit(Key::PageUp) {
            *at = at.saturating_sub(10);
        }
        *at = (*at).min(len - 1);
    }
    (hit(Key::Enter), hit(Key::Escape))
}

/// Text with some letters marked, as in a search result.
pub fn marked_text(p: &Painter, at: Pos2, s: &str, hits: &[usize], font: &FontId, width: f32) -> Rect {
    let c = theme::p();
    let mut job = egui::text::LayoutJob::default();
    for (i, ch) in s.chars().enumerate() {
        let on = hits.contains(&i);
        // As in WebStorm: the letters that match on the colour of found text.
        let mut f = egui::TextFormat::simple(font.clone(), c.text);
        if on {
            f.background = c.found;
        }
        job.append(ch.encode_utf8(&mut [0; 4]), 0.0, f);
    }
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    let g = p.layout_job(job);
    let r = Align2::LEFT_CENTER.anchor_size(at, g.size());
    p.galley(r.min, g, c.text);
    r
}

/// A field that opens a list: shows `now`, and `items` in a menu under it. Returns
/// the picked item's place.
pub fn dropdown(ui: &mut Ui, id: Id, now: &str, items: &[String], width: f32) -> Option<usize> {
    let p = theme::p();
    let (r, resp) = ui.allocate_exact_size(vec2(width, 28.0), Sense::click());
    let r = r.shrink2(vec2(0.0, 1.0));
    let fill = if resp.hovered() { p.hover } else { p.field };
    ui.painter().rect(
        r,
        theme::R_FIELD,
        fill,
        Stroke::new(1.0, p.field_edge),
        egui::StrokeKind::Inside,
    );
    focus_ring(ui, &resp, r.expand(2.0), theme::R_FIELD + 2.0);
    let clip = ui
        .painter()
        .with_clip_rect(r.shrink2(vec2(10.0, 0.0)).with_max_x(r.right() - 26.0));
    clip.text(
        pos2(r.left() + 10.0, r.center().y),
        Align2::LEFT_CENTER,
        now,
        theme::ui(13.0),
        p.text,
    );
    icons::mono(
        ui.painter(),
        "chevron-down",
        pos2(r.right() - 14.0, r.center().y),
        14.0,
        p.dim,
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, now));
    let mut picked = None;
    egui::Popup::menu(&resp)
        .id(id)
        .frame(popup_frame())
        .width(width)
        .show(|ui| {
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                for (i, item) in items.iter().enumerate() {
                    let on = item == now;
                    if menu_item(ui, if on { "check" } else { "" }, item, "", true).clicked() {
                        picked = Some(i);
                        // A click closes the list by itself; Enter on a focused item
                        // does not, and the next click would only close it.
                        ui.close();
                    }
                }
            });
        });
    picked
}

/// A round colour to pick; `on` is ringed. A colour of `None` is drawn as "none" (a
/// slash), for "the theme's own".
pub fn swatch(ui: &mut Ui, color: Option<Color32>, on: bool, tip: &str) -> Response {
    let p = theme::p();
    let (r, resp) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
    let c = r.center();
    match color {
        Some(col) => {
            ui.painter().circle_filled(c, 9.0, col);
        }
        None => {
            ui.painter().circle_stroke(c, 8.5, Stroke::new(1.0, p.dim));
            ui.painter()
                .line_segment([c + vec2(-6.0, 6.0), c + vec2(6.0, -6.0)], Stroke::new(1.0, p.dim));
        }
    }
    if on {
        ui.painter().circle_stroke(c, 12.0, Stroke::new(2.0, p.text));
    } else if resp.hovered() {
        ui.painter().circle_stroke(c, 12.0, Stroke::new(1.0, p.field_edge));
    }
    if resp.has_focus() {
        ui.painter().circle_stroke(c, 13.0, Stroke::new(1.5, p.focus));
    }
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, tip));
    resp.on_hover_text(tip)
}

/// A tab in a tool window's header that shows one of its views (no close button):
/// the chosen one is underlined.
pub fn header_tab(ui: &mut Ui, title: &str, on: bool) -> Response {
    let p = theme::p();
    let g = ui.painter().layout_no_wrap(title.into(), theme::ui(13.0), p.text);
    let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 20.0, crate::shell::HEAD), Sense::click());
    if on {
        ui.painter()
            .hline(r.x_range(), r.bottom() - 1.5, Stroke::new(3.0, p.accent));
    } else if resp.hovered() {
        ui.painter().rect_filled(r.shrink2(vec2(0.0, 6.0)), 4.0, p.hover);
    }
    let color = if on || resp.hovered() { p.text } else { p.dim };
    ui.painter()
        .galley(pos2(r.left() + 10.0, r.center().y - g.size().y / 2.0), g, color);
    if resp.has_focus() {
        ui.painter()
            .rect_stroke(r.shrink(3.0), 4.0, Stroke::new(1.5, p.focus), StrokeKind::Inside);
    }
    resp.widget_info(|| WidgetInfo::selected(Role::Tab, true, on, title));
    resp
}

/// A colour chosen on a square of saturation and brightness, a strip of hue and, with
/// `alpha`, a strip of opacity, or typed as its hex code. True when it changed.
pub fn color_picker(ui: &mut Ui, color: &mut Color32, alpha: bool) -> bool {
    use egui::ecolor::Hsva;
    let p = theme::p();
    let id = ui.scope_id().with("color picker");
    // Kept between frames: a grey has no hue of its own, and the hue must survive
    // dragging through one.
    let mut hsva = ui
        .data(|d| d.get_temp::<(Color32, Hsva)>(id))
        .filter(|(c, _)| c == color)
        .map_or_else(|| Hsva::from(*color), |(_, h)| h);
    let before = *color;
    let w = 220.0;
    let edge = Stroke::new(1.0, p.edge);
    let opaque = |h: f32, s: f32, v: f32| Color32::from(Hsva::new(h, s, v, 1.0));

    // Saturation across, brightness down.
    let (sq, r) = ui.allocate_exact_size(vec2(w, 150.0), Sense::click_and_drag());
    let mut mesh = egui::Mesh::default();
    const N: usize = 12;
    for j in 0..=N {
        for i in 0..=N {
            let (s, v) = (i as f32 / N as f32, 1.0 - j as f32 / N as f32);
            let at = pos2(sq.left() + s * sq.width(), sq.top() + (1.0 - v) * sq.height());
            mesh.colored_vertex(at, opaque(hsva.h, s, v));
            if i < N && j < N {
                let k = (j * (N + 1) + i) as u32;
                let row = (N + 1) as u32;
                mesh.add_triangle(k, k + 1, k + row);
                mesh.add_triangle(k + 1, k + row + 1, k + row);
            }
        }
    }
    ui.painter().add(egui::Shape::mesh(mesh));
    ui.painter().rect_stroke(sq, 0.0, edge, StrokeKind::Outside);
    if let Some(q) = r.interact_pointer_pos() {
        hsva.s = ((q.x - sq.left()) / sq.width()).clamp(0.0, 1.0);
        hsva.v = 1.0 - ((q.y - sq.top()) / sq.height()).clamp(0.0, 1.0);
    }
    let dot = pos2(sq.left() + hsva.s * sq.width(), sq.top() + (1.0 - hsva.v) * sq.height());
    let ring = if hsva.v > 0.55 { Color32::BLACK } else { Color32::WHITE };
    ui.painter().circle_stroke(dot, 5.0, Stroke::new(1.5, ring));
    r.widget_info(|| WidgetInfo::labeled(Role::Slider, true, "Saturation and brightness"));

    // A strip that moves `value` (0 to 1) along its length.
    let strip = |ui: &mut Ui, value: &mut f32, color_at: &dyn Fn(f32) -> Color32, checkers: bool, name: &str| {
        ui.add_space(8.0);
        let (s, r) = ui.allocate_exact_size(vec2(w, 12.0), Sense::click_and_drag());
        if checkers {
            let mut x = s.left();
            let mut odd = false;
            while x < s.right() {
                for (y, shade) in [(s.top(), odd), (s.center().y, !odd)] {
                    let c = if shade {
                        Color32::from_gray(200)
                    } else {
                        Color32::from_gray(150)
                    };
                    let cell = Rect::from_min_max(pos2(x, y), pos2((x + 6.0).min(s.right()), y + 6.0));
                    ui.painter().rect_filled(cell, 0.0, c);
                }
                x += 6.0;
                odd = !odd;
            }
        }
        let mut mesh = egui::Mesh::default();
        const M: usize = 24;
        for i in 0..=M {
            let t = i as f32 / M as f32;
            let x = s.left() + t * s.width();
            mesh.colored_vertex(pos2(x, s.top()), color_at(t));
            mesh.colored_vertex(pos2(x, s.bottom()), color_at(t));
            if i < M {
                let k = (i * 2) as u32;
                mesh.add_triangle(k, k + 1, k + 2);
                mesh.add_triangle(k + 1, k + 3, k + 2);
            }
        }
        ui.painter().add(egui::Shape::mesh(mesh));
        ui.painter().rect_stroke(s, 0.0, edge, StrokeKind::Outside);
        if let Some(q) = r.interact_pointer_pos() {
            *value = ((q.x - s.left()) / s.width()).clamp(0.0, 1.0);
        }
        let x = s.left() + *value * s.width();
        let knob = Rect::from_center_size(pos2(x, s.center().y), vec2(5.0, 16.0));
        ui.painter().rect_filled(knob, 1.5, Color32::WHITE);
        ui.painter()
            .rect_stroke(knob, 1.5, Stroke::new(1.0, Color32::from_gray(60)), StrokeKind::Outside);
        r.widget_info(|| WidgetInfo::labeled(Role::Slider, true, name));
    };
    strip(ui, &mut hsva.h, &|t| opaque(t, 1.0, 1.0), false, "Hue");
    if alpha {
        let (h, s, v) = (hsva.h, hsva.s, hsva.v);
        strip(
            ui,
            &mut hsva.a,
            &|t| Color32::from(Hsva::new(h, s, v, t)),
            true,
            "Opacity",
        );
    }

    // The colour as it is now, and its code to type.
    ui.add_space(10.0);
    let typed_id = id.with("hex");
    ui.horizontal(|ui| {
        let (c, _) = ui.allocate_exact_size(vec2(32.0, 24.0), Sense::hover());
        ui.painter().rect_filled(c, 4.0, Color32::from(hsva));
        ui.painter().rect_stroke(c, 4.0, edge, StrokeKind::Inside);
        ui.add_space(4.0);
        let now = Color32::from(hsva);
        let mut typed = ui
            .data(|d| d.get_temp::<String>(typed_id))
            .unwrap_or_else(|| theme::hex(now));
        let resp = field(ui, typed_id.with("field"), &mut typed, "#rrggbb", w - 40.0);
        if resp.changed()
            && let Some(c) = theme::parse(typed.trim())
        {
            hsva = Hsva::from(c);
        }
        if !resp.has_focus() {
            typed = theme::hex(Color32::from(hsva));
        }
        ui.data_mut(|d| d.insert_temp(typed_id, typed));
    });

    if !alpha {
        hsva.a = 1.0;
    }
    *color = Color32::from(hsva);
    ui.data_mut(|d| d.insert_temp(id, (*color, hsva)));
    *color != before
}

/// The menu of a button, in the interface's colours wherever the button is drawn
/// (the toolbar and the editor may have colours of their own).
pub fn menu_of<R>(button: &Response, add: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    let _ui = theme::on(theme::Surface::Ui);
    egui::Popup::menu(button)
        .frame(popup_frame())
        .show(|ui| {
            theme::restyle(ui);
            add(ui)
        })
        .map(|r| r.inner)
}

/// A field that opens a list with a search field on top, for long lists (fonts).
/// `items` are (shown name, small note); returns the picked item's place.
pub fn dropdown_find(ui: &mut Ui, id: Id, now: &str, items: &[(String, &str)], width: f32) -> Option<usize> {
    let p = theme::p();
    let (r, resp) = ui.allocate_exact_size(vec2(width, 28.0), Sense::click());
    let r = r.shrink2(vec2(0.0, 1.0));
    let fill = if resp.hovered() { p.hover } else { p.field };
    ui.painter().rect(
        r,
        theme::R_FIELD,
        fill,
        Stroke::new(1.0, p.field_edge),
        egui::StrokeKind::Inside,
    );
    focus_ring(ui, &resp, r.expand(2.0), theme::R_FIELD + 2.0);
    let clip = ui
        .painter()
        .with_clip_rect(r.shrink2(vec2(10.0, 0.0)).with_max_x(r.right() - 26.0));
    clip.text(
        pos2(r.left() + 10.0, r.center().y),
        Align2::LEFT_CENTER,
        now,
        theme::ui(13.0),
        p.text,
    );
    icons::mono(
        ui.painter(),
        "chevron-down",
        pos2(r.right() - 14.0, r.center().y),
        14.0,
        p.dim,
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, now));
    let query_id = id.with("query");
    let mut picked = None;
    let shown = egui::Popup::menu(&resp)
        .id(id)
        .frame(popup_frame())
        .width(width)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            let mut q: String = ui.data(|d| d.get_temp(query_id)).unwrap_or_default();
            let field_id = id.with("field");
            field(ui, field_id, &mut q, "Type to find", width - 12.0);
            if ui.memory(|m| m.focused().is_none()) {
                ui.memory_mut(|m| m.request_focus(field_id));
            }
            let words = q.to_lowercase();
            // Enter takes the first that has the name typed, as it is shown at the top.
            let first = items
                .iter()
                .position(|(name, _)| words.is_empty() || name.to_lowercase().contains(&words));
            if ui.input(|i| i.key_pressed(egui::Key::Enter)) && !words.is_empty() {
                picked = first;
            }
            ui.add_space(4.0);
            egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                let mut n = 0;
                for (i, (name, note)) in items.iter().enumerate() {
                    if !words.is_empty() && !name.to_lowercase().contains(&words) {
                        continue;
                    }
                    n += 1;
                    // Long lists draw only what may be seen.
                    if n > 300 {
                        break;
                    }
                    if menu_item(ui, if name == now { "check" } else { "" }, name, note, true).clicked() {
                        picked = Some(i);
                        ui.close();
                    }
                }
                if n == 0 {
                    ui.label(egui::RichText::new("Nothing has that name.").color(p.dim));
                }
            });
            ui.data_mut(|d| d.insert_temp(query_id, q));
        });
    if picked.is_some() {
        egui::Popup::close_id(ui.ctx(), id);
    }
    if shown.is_none() {
        ui.data_mut(|d| d.remove::<String>(query_id));
    }
    picked
}
