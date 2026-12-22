//! The window's own title bar, when the IDE draws it: the toolbar moves the window,
//! a double click fills the screen, the window's buttons sit at its right end, and
//! its edges resize it. "Use the system title bar" in Settings gives this back to
//! the window manager.

use egui::{
    Align2, Color32, CursorIcon, Id, Pos2, Rect, ResizeDirection, Sense, Stroke, Ui, ViewportCommand, pos2, vec2,
};

use crate::ide::Ide;
use crate::theme;

/// The width of one window button.
const BUTTON: f32 = 44.0;
/// How near an edge the pointer resizes the window.
const EDGE: f32 = 5.0;

/// The IDE draws the title bar itself.
pub fn ours(ide: &Ide) -> bool {
    !ide.settings.system_title_bar
}

fn maximized(ui: &Ui) -> bool {
    ui.input(|i| i.viewport().maximized.unwrap_or(false))
}

/// The part of `bar` left for the toolbar, and the window's buttons drawn in the rest.
/// Add this before anything else in the bar: what comes later lies over the space
/// that moves the window.
pub fn title_bar(ui: &mut Ui, ide: &Ide, bar: Rect) -> Rect {
    if !ours(ide) {
        return bar;
    }
    let buttons = Rect::from_min_max(pos2(bar.right() - BUTTON * 3.0, bar.top()), bar.max);
    let rest = Rect::from_min_max(bar.min, pos2(buttons.left(), bar.bottom()));
    // Setup draws a title bar over the page's own: one for each layer.
    let drag = ui.interact(
        rest,
        Id::unique(("move the window", ui.layer_id())),
        Sense::click_and_drag(),
    );
    if drag.double_clicked() {
        ui.send_viewport_cmd(ViewportCommand::Maximized(!maximized(ui)));
    } else if drag.drag_started() && maximized(ui) && !asks_window_manager() {
        // As WebStorm: the window comes back to its size, under the pointer.
        restore_under_pointer(ui, ide);
    } else if drag.drag_started() {
        if asks_window_manager() {
            ui.send_viewport_cmd(ViewportCommand::StartDrag);
        } else {
            grab(ui, None);
        }
    }
    window_buttons(ui, buttons);
    rest
}

fn window_buttons(ui: &mut Ui, area: Rect) {
    let p = theme::p();
    let full = maximized(ui);
    let kinds = [
        ("Minimize", 0),
        (if full { "Restore" } else { "Maximize" }, 1),
        ("Close", 2),
    ];
    for (n, (name, kind)) in kinds.into_iter().enumerate() {
        let r = Rect::from_min_size(
            pos2(area.left() + n as f32 * BUTTON, area.top()),
            vec2(BUTTON, area.height()),
        );
        let resp = ui.interact(r, Id::unique(("window button", kind, ui.layer_id())), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
        let close = kind == 2;
        let ink = if resp.hovered() {
            if close {
                ui.painter().rect_filled(r, 0.0, Color32::from_rgb(0xc4, 0x2b, 0x1c));
                Color32::WHITE
            } else {
                ui.painter().rect_filled(r, 0.0, p.hover);
                p.text
            }
        } else {
            p.dim
        };
        let c = r.center();
        let s = Stroke::new(1.0, ink);
        match kind {
            0 => {
                ui.painter().hline(c.x - 5.0..=c.x + 5.0, c.y + 0.5, s);
            }
            1 if full => {
                // Two windows, one behind the other.
                let front = Rect::from_center_size(c + vec2(-1.5, 1.5), vec2(8.0, 8.0));
                ui.painter().rect_stroke(front, 1.0, s, egui::StrokeKind::Inside);
                ui.painter().line(
                    vec![
                        front.left_top() + vec2(3.0, -3.0),
                        pos2(front.right() + 3.0, front.top() - 3.0),
                        pos2(front.right() + 3.0, front.bottom() - 3.0),
                    ],
                    s,
                );
            }
            1 => {
                ui.painter().rect_stroke(
                    Rect::from_center_size(c, vec2(10.0, 10.0)),
                    1.0,
                    s,
                    egui::StrokeKind::Inside,
                );
            }
            _ => {
                let d = 5.0;
                ui.painter().line_segment([c + vec2(-d, -d), c + vec2(d, d)], s);
                ui.painter().line_segment([c + vec2(-d, d), c + vec2(d, -d)], s);
            }
        }
        if resp.on_hover_text(name).clicked() {
            ui.send_viewport_cmd(match kind {
                0 => ViewportCommand::Minimized(true),
                1 => ViewportCommand::Maximized(!full),
                _ => ViewportCommand::Close,
            });
        }
    }
}

/// A strip on top of a page that has no toolbar (Welcome, Zen): it moves the window
/// and holds its buttons. `title` is written in its middle, as a title bar does.
pub fn strip(ui: &mut Ui, ide: &Ide, top: Rect, title: &str) {
    if !ours(ide) {
        return;
    }
    let rest = title_bar(ui, ide, top);
    ui.painter().text(
        rest.center() + vec2(BUTTON * 1.5, 0.0),
        Align2::CENTER_CENTER,
        title,
        theme::ui(12.5),
        theme::p().dim,
    );
}

/// Resizes the window from its edges and corners. Call it first in a frame.
pub fn edges(ui: &mut Ui, ide: &Ide) {
    if !ours(ide) {
        return;
    }
    follow(ui);
    if maximized(ui) {
        return;
    }
    let screen = ui.ctx().content_rect();
    let Some(q) = ui.input(|i| i.pointer.hover_pos()) else {
        return;
    };
    let Some(way) = direction(screen, q) else { return };
    ui.ctx().set_cursor_icon(match way {
        ResizeDirection::North | ResizeDirection::South => CursorIcon::ResizeVertical,
        ResizeDirection::East | ResizeDirection::West => CursorIcon::ResizeHorizontal,
        ResizeDirection::NorthWest | ResizeDirection::SouthEast => CursorIcon::ResizeNwSe,
        ResizeDirection::NorthEast | ResizeDirection::SouthWest => CursorIcon::ResizeNeSw,
    });
    if ui.input(|i| i.pointer.primary_pressed()) {
        if asks_window_manager() {
            ui.send_viewport_cmd(ViewportCommand::BeginResize(way));
        } else {
            grab(ui, Some(way));
        }
    }
}

/// On Wayland only the compositor may move a window, so it is asked to. On X11 the
/// IDE moves and resizes the window itself: asked, some window managers (xfwm4) take
/// the pointer and do nothing, and the release of the button never comes back.
fn asks_window_manager() -> bool {
    use std::sync::OnceLock;
    static WAYLAND: OnceLock<bool> = OnceLock::new();
    *WAYLAND.get_or_init(|| std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty()))
}

/// A move or resize the IDE does itself, while the button is held.
#[derive(Clone, Copy)]
struct Grab {
    way: Option<ResizeDirection>,
    /// Where the pointer was on the screen, and the window, when it began.
    from: Pos2,
    window: Rect,
    /// The same place in pixels, as the X server tells it: then the window follows the
    /// pointer itself, not its place in a window that is still moving.
    screen_from: Option<Pos2>,
}

fn restore_under_pointer(ui: &Ui, ide: &Ide) {
    let zoom = ui.ctx().zoom_factor();
    let size = vec2(1440.0, 900.0);
    let size = ide.memory.window.map_or(size, egui::Vec2::from) / zoom;
    let Some((screen, q)) = ui.input(|i| Some((i.viewport().outer_rect?, i.pointer.interact_pos()?))) else {
        return;
    };
    let part = (q.x / screen.width()).clamp(0.0, 1.0);
    let at = screen.min + q.to_vec2();
    let window = Rect::from_min_size(pos2(at.x - size.x * part, at.y - q.y), size);
    ui.send_viewport_cmd(ViewportCommand::Maximized(false));
    ui.send_viewport_cmd(ViewportCommand::InnerSize(size));
    ui.send_viewport_cmd(ViewportCommand::OuterPosition(window.min));
    let g = Grab {
        way: None,
        from: at,
        window,
        screen_from: crate::desktop::pointer_on_screen(),
    };
    ui.ctx().data_mut(|d| d.insert_temp(grab_id(), g));
}

fn grab_id() -> Id {
    Id::unique("window grab")
}

fn grab(ui: &Ui, way: Option<ResizeDirection>) {
    // From where the button went down: a drag is only known once the pointer has gone
    // a few points, and that first stretch belongs to the move too.
    let at = ui.input(|i| {
        let now = i.pointer.interact_pos()?;
        Some((i.viewport().outer_rect?, i.pointer.press_origin().unwrap_or(now), now))
    });
    if let Some((window, q, now)) = at {
        let ppp = ui.ctx().pixels_per_point();
        let g = Grab {
            way,
            from: window.min + q.to_vec2(),
            window,
            screen_from: crate::desktop::pointer_on_screen().map(|p| p - (now - q) * ppp),
        };
        ui.ctx().data_mut(|d| d.insert_temp(grab_id(), g));
    }
}

/// Follows the pointer while the IDE itself moves or resizes the window.
pub fn follow(ui: &Ui) {
    let Some(g) = ui.ctx().data(|d| d.get_temp::<Grab>(grab_id())) else {
        return;
    };
    let (up, moved, now) = ui.input(|i| {
        let moved = i.events.iter().any(|e| matches!(e, egui::Event::PointerMoved(_)));
        // A release ends it, even when the next press came in the same frame.
        let released = i.events.iter().any(|e| {
            matches!(
                e,
                egui::Event::PointerButton {
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    ..
                }
            )
        });
        let now = i
            .viewport()
            .outer_rect
            .zip(i.pointer.latest_pos())
            .map(|(w, q)| w.min + q.to_vec2());
        (released || !i.pointer.primary_down(), moved, now)
    });
    // The grab ends with the release, after the last move: a release in the same frame
    // as the pointer's last step still takes the window there.
    if up {
        ui.ctx().data_mut(|d| d.remove::<Grab>(grab_id()));
        if g.screen_from.is_none() {
            return;
        }
    }
    // From the pointer on the screen when the X server can tell it; the window's own
    // place lags behind the commands that move it, and a move from it swings back.
    let ppp = ui.ctx().pixels_per_point();
    let d = match (g.screen_from, crate::desktop::pointer_on_screen()) {
        (Some(from), Some(at)) => {
            // Asked every frame while held, not only when an event came.
            ui.ctx().request_repaint();
            ((at - from) / ppp).round()
        }
        _ => {
            let Some(now) = now.filter(|_| moved) else { return };
            now - g.from
        }
    };
    let w = g.window;
    let here = ui.input(|i| i.viewport().outer_rect);
    let small = vec2(760.0, 480.0) / ui.ctx().zoom_factor();
    match g.way {
        None => {
            // Asked only when it is not there yet: no stream of moves to the same place.
            let to = w.min + d;
            if here.is_none_or(|h| (h.min - to).length() * ppp >= 1.0) {
                ui.send_viewport_cmd(ViewportCommand::OuterPosition(to));
            }
        }
        Some(way) => {
            let (mut l, mut t, mut r, mut b) = (w.left(), w.top(), w.right(), w.bottom());
            use ResizeDirection as R;
            if matches!(way, R::West | R::NorthWest | R::SouthWest) {
                l = (l + d.x).min(r - small.x);
            }
            if matches!(way, R::East | R::NorthEast | R::SouthEast) {
                r = (r + d.x).max(l + small.x);
            }
            if matches!(way, R::North | R::NorthWest | R::NorthEast) {
                t = (t + d.y).min(b - small.y);
            }
            if matches!(way, R::South | R::SouthWest | R::SouthEast) {
                b = (b + d.y).max(t + small.y);
            }
            if (l, t) != (w.left(), w.top()) {
                ui.send_viewport_cmd(ViewportCommand::OuterPosition(pos2(l, t)));
            }
            ui.send_viewport_cmd(ViewportCommand::InnerSize(vec2(r - l, b - t)));
        }
    }
    if up {
        return;
    }
    ui.ctx().set_cursor_icon(if g.way.is_some() {
        ui.ctx().output(|o| o.cursor_icon)
    } else {
        CursorIcon::Grabbing
    });
}

/// Which edge or corner of `screen` the point is on, if it is on one.
fn direction(screen: Rect, q: Pos2) -> Option<ResizeDirection> {
    let corner = EDGE * 3.0;
    let left = q.x - screen.left() < EDGE;
    let right = screen.right() - q.x < EDGE;
    let top = q.y - screen.top() < EDGE;
    let bottom = screen.bottom() - q.y < EDGE;
    let near_left = q.x - screen.left() < corner;
    let near_right = screen.right() - q.x < corner;
    let near_top = q.y - screen.top() < corner;
    let near_bottom = screen.bottom() - q.y < corner;
    Some(match () {
        _ if (top && near_left) || (left && near_top) => ResizeDirection::NorthWest,
        _ if (top && near_right) || (right && near_top) => ResizeDirection::NorthEast,
        _ if (bottom && near_left) || (left && near_bottom) => ResizeDirection::SouthWest,
        _ if (bottom && near_right) || (right && near_bottom) => ResizeDirection::SouthEast,
        _ if top => ResizeDirection::North,
        _ if bottom => ResizeDirection::South,
        _ if left => ResizeDirection::West,
        _ if right => ResizeDirection::East,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges_and_corners_resize_their_way() {
        let s = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        assert!(matches!(direction(s, pos2(400.0, 1.0)), Some(ResizeDirection::North)));
        assert!(matches!(direction(s, pos2(799.0, 300.0)), Some(ResizeDirection::East)));
        assert!(matches!(
            direction(s, pos2(2.0, 598.0)),
            Some(ResizeDirection::SouthWest)
        ));
        assert!(matches!(
            direction(s, pos2(10.0, 2.0)),
            Some(ResizeDirection::NorthWest)
        ));
        assert!(direction(s, pos2(400.0, 300.0)).is_none());
    }
}
