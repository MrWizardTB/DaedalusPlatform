//! One size on every monitor, and where the pointer really is.
//!
//! On X11 without a DPI setting, winit gives each monitor its own scale from its size
//! (a laptop's 1.5, a large external screen's 1.0). A window dragged from one to the
//! other then changed scale half way, winit resized it by that much, its middle went
//! back over the edge, and it flipped back: the window shook. WebStorm keeps one scale
//! on X11; so does the IDE now. The scale of the monitor it started on stays, by
//! setting egui's zoom so that its pixels per point do not change, and the window keeps
//! its size in pixels when it crosses.

use egui::{Context, Id, Pos2};

fn base_id() -> Id {
    Id::unique("scale: the monitor's scale at the start")
}

fn wanted_id() -> Id {
    Id::unique("scale: the zoom chosen in the settings")
}

/// The zoom that keeps `wanted` at the start's scale on a monitor of scale `native`.
pub fn steady_zoom(wanted: f32, base: f32, native: f32) -> f32 {
    if native > 0.0 && base > 0.0 {
        wanted * base / native
    } else {
        wanted
    }
}

/// The zoom of the settings, kept at the same size on every monitor.
pub fn set_zoom(ctx: &Context, wanted: f32) {
    ctx.data_mut(|d| d.insert_temp(wanted_id(), wanted));
    apply(ctx);
}

/// Sets egui's zoom for the monitor the window is on now. `true` when it changed.
pub fn apply(ctx: &Context) -> bool {
    let Some(native) = ctx.native_pixels_per_point() else {
        return false;
    };
    let base = ctx.data_mut(|d| *d.get_temp_mut_or_insert_with(base_id(), || native));
    let wanted = ctx.data(|d| d.get_temp::<f32>(wanted_id())).unwrap_or(1.0);
    let zoom = steady_zoom(wanted, base, native);
    if (ctx.zoom_factor() - zoom).abs() > 1e-4 {
        ctx.set_zoom_factor(zoom);
        return true;
    }
    false
}

/// Where the pointer is on the whole screen, in pixels, asked of the X server: unlike
/// the pointer's place in the window, it does not depend on where the window has got
/// to, so a window moved by hand follows it without lagging and swinging back.
/// `None` off X11.
pub fn pointer_on_screen() -> Option<Pos2> {
    #[cfg(target_os = "linux")]
    {
        use std::sync::{Mutex, OnceLock};
        use x11rb::connection::Connection;
        use x11rb::protocol::xproto::ConnectionExt;
        use x11rb::rust_connection::RustConnection;
        static X: OnceLock<Option<(Mutex<RustConnection>, u32)>> = OnceLock::new();
        let (conn, root) = X
            .get_or_init(|| {
                // Only on X11: on Wayland a window cannot move itself anyway.
                if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty()) {
                    return None;
                }
                let (conn, screen) = x11rb::connect(None).ok()?;
                let root = conn.setup().roots.get(screen)?.root;
                Some((Mutex::new(conn), root))
            })
            .as_ref()?;
        let conn = conn.lock().ok()?;
        let reply = conn.query_pointer(*root).ok()?.reply().ok()?;
        Some(Pos2::new(f32::from(reply.root_x), f32::from(reply.root_y)))
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_size_stays_the_same_on_every_monitor() {
        // Started on a laptop at 1.5 with the zoom at 90 %: 1.35 pixels a point.
        let base = 1.5;
        for native in [1.5, 1.0, 2.0, 1.25] {
            let zoom = steady_zoom(0.9, base, native);
            assert!((zoom * native - 1.35).abs() < 1e-5, "{native}");
        }
        assert_eq!(steady_zoom(1.1, 0.0, 1.0), 1.1);
    }
}
