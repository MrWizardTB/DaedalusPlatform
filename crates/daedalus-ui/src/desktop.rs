//! One scale on every monitor, and where the pointer really is.
//!
//! On X11 with no DPI set (no `Xft.dpi`, no `Xft/DPI` in XSETTINGS), winit gives each
//! monitor its own scale from its size: here a laptop's 1.5 and a large external
//! screen's 1.0. A window dragged from one to the other changed scale half way, winit
//! resized it by that much, its middle went back over the edge, and it flipped back: the
//! window shook. WebStorm keeps one scale on X11; so does the IDE now. Before its window
//! opens, it measures the monitor under the pointer as winit would, and starts itself
//! again with that scale for every monitor (`WINIT_X11_SCALE_FACTOR`). Where a DPI is
//! set, winit already uses one scale everywhere and nothing is done.

use egui::Pos2;

/// winit's scale for a monitor of `px` pixels and `mm` millimetres: pixels per
/// millimetre, in steps of 1/12 of 96 dpi, never under 1.
pub fn scale_of(px: (u32, u32), mm: (u32, u32)) -> f64 {
    if mm.0 == 0 || mm.1 == 0 {
        return 1.0;
    }
    let ppmm = ((f64::from(px.0) * f64::from(px.1)) / (f64::from(mm.0) * f64::from(mm.1))).sqrt();
    let f = ((ppmm * (12.0 * 25.4 / 96.0)).round() / 12.0).max(1.0);
    if f <= 20.0 { f } else { 1.0 }
}

/// On X11 with no DPI set, starts the program again with one scale for every monitor.
/// Returns when there is nothing to do, or when starting again failed.
pub fn one_scale_everywhere() {
    #[cfg(target_os = "linux")]
    {
        use daedalus_platform::process::{OWN_SCALE, restart_with};
        if std::env::var_os("WINIT_X11_SCALE_FACTOR").is_some() || std::env::var_os(OWN_SCALE).is_some() {
            return;
        }
        let Some(scale) = x11::start_scale() else { return };
        let e = restart_with(&[
            ("WINIT_X11_SCALE_FACTOR", format!("{scale}")),
            (OWN_SCALE, "1".to_string()),
        ]);
        eprintln!("could not start again with one scale: {e}");
    }
}

/// Where the pointer is on the whole screen, in pixels, asked of the X server: unlike
/// the pointer's place in the window, it does not depend on where the window has got
/// to, so a window moved by hand follows it without lagging and swinging back.
/// `None` off X11.
pub fn pointer_on_screen() -> Option<Pos2> {
    #[cfg(target_os = "linux")]
    {
        x11::pointer()
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// Brings the window of another of the IDE's programs to the front. `false` where
/// that cannot be done (off X11, or the window was not found).
pub fn raise_window_of(pid: u32) -> bool {
    #[cfg(target_os = "linux")]
    {
        x11::raise(pid).is_some()
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pid;
        false
    }
}

#[cfg(target_os = "linux")]
mod x11 {
    use std::sync::{Mutex, OnceLock};

    use egui::Pos2;
    use x11rb::connection::Connection;
    use x11rb::protocol::randr::ConnectionExt as _;
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _};
    use x11rb::rust_connection::RustConnection;

    fn wayland() -> bool {
        std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
    }

    fn connection() -> Option<&'static (Mutex<RustConnection>, u32)> {
        static X: OnceLock<Option<(Mutex<RustConnection>, u32)>> = OnceLock::new();
        X.get_or_init(|| {
            // Only on X11: on Wayland a window cannot move itself anyway.
            if wayland() {
                return None;
            }
            let (conn, screen) = x11rb::connect(None).ok()?;
            let root = conn.setup().roots.get(screen)?.root;
            Some((Mutex::new(conn), root))
        })
        .as_ref()
    }

    /// Asks the window manager to make the window of `pid` the active one, as a pager
    /// would (so focus-stealing prevention lets it through).
    pub fn raise(pid: u32) -> Option<()> {
        use x11rb::protocol::xproto::{ClientMessageEvent, EventMask};
        let (conn, root) = connection()?;
        let conn = conn.lock().ok()?;
        let atom = |name: &str| Some(conn.intern_atom(false, name.as_bytes()).ok()?.reply().ok()?.atom);
        let (list, wm_pid, active) = (
            atom("_NET_CLIENT_LIST")?,
            atom("_NET_WM_PID")?,
            atom("_NET_ACTIVE_WINDOW")?,
        );
        let windows = conn
            .get_property(false, *root, list, AtomEnum::WINDOW, 0, 4096)
            .ok()?
            .reply()
            .ok()?;
        let window = windows.value32()?.find(|w| {
            conn.get_property(false, *w, wm_pid, AtomEnum::CARDINAL, 0, 1)
                .ok()
                .and_then(|c| c.reply().ok())
                .and_then(|r| r.value32().and_then(|mut v| v.next()))
                == Some(pid)
        })?;
        let event = ClientMessageEvent::new(32, window, active, [2, 0, 0, 0, 0]);
        let mask = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
        conn.send_event(false, *root, mask, event).ok()?;
        conn.flush().ok()?;
        Some(())
    }

    pub fn pointer() -> Option<Pos2> {
        let (conn, root) = connection()?;
        let conn = conn.lock().ok()?;
        let reply = conn.query_pointer(*root).ok()?.reply().ok()?;
        Some(Pos2::new(f32::from(reply.root_x), f32::from(reply.root_y)))
    }

    /// Whether the user set a DPI that winit uses for every monitor.
    fn dpi_is_set(conn: &RustConnection, root: u32) -> bool {
        let resources = conn
            .get_property(false, root, AtomEnum::RESOURCE_MANAGER, AtomEnum::STRING, 0, 1 << 20)
            .ok()
            .and_then(|c| c.reply().ok())
            .is_some_and(|r| String::from_utf8_lossy(&r.value).contains("Xft.dpi"));
        resources || xsettings_has_dpi(conn).unwrap_or(false)
    }

    /// Whether the XSETTINGS manager of the screen holds `Xft/DPI`.
    fn xsettings_has_dpi(conn: &RustConnection) -> Option<bool> {
        let atom = |name: &str| Some(conn.intern_atom(false, name.as_bytes()).ok()?.reply().ok()?.atom);
        let owner = conn
            .get_selection_owner(atom("_XSETTINGS_S0")?)
            .ok()?
            .reply()
            .ok()?
            .owner;
        if owner == 0 {
            return Some(false);
        }
        let settings = atom("_XSETTINGS_SETTINGS")?;
        let reply = conn
            .get_property(false, owner, settings, settings, 0, 1 << 20)
            .ok()?
            .reply()
            .ok()?;
        Some(reply.value.windows(7).any(|w| w == b"Xft/DPI"))
    }

    /// The scale winit would give the monitor under the pointer, when no DPI is set and
    /// the monitors do not all have the same one; `None` otherwise.
    pub fn start_scale() -> Option<f64> {
        if wayland() {
            return None;
        }
        let (conn, screen) = x11rb::connect(None).ok()?;
        let root = conn.setup().roots.get(screen)?.root;
        if dpi_is_set(&conn, root) {
            return None;
        }
        let monitors = conn.randr_get_monitors(root, true).ok()?.reply().ok()?.monitors;
        let scales: Vec<(f64, i32, i32, i32, i32)> = monitors
            .iter()
            .map(|m| {
                let s = super::scale_of(
                    (u32::from(m.width), u32::from(m.height)),
                    (m.width_in_millimeters, m.height_in_millimeters),
                );
                (
                    s,
                    i32::from(m.x),
                    i32::from(m.y),
                    i32::from(m.width),
                    i32::from(m.height),
                )
            })
            .collect();
        let first = scales.first()?.0;
        // One monitor, or all alike: winit keeps one scale already.
        if scales.iter().all(|s| (s.0 - first).abs() < 1e-9) {
            return None;
        }
        let q = conn.query_pointer(root).ok()?.reply().ok()?;
        let (px, py) = (i32::from(q.root_x), i32::from(q.root_y));
        let under = scales
            .iter()
            .find(|(_, x, y, w, h)| px >= *x && px < x + w && py >= *y && py < y + h)
            .or_else(|| {
                let primary = monitors.iter().position(|m| m.primary)?;
                scales.get(primary)
            })
            .unwrap_or(&scales[0]);
        Some(under.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scale_is_winit_s() {
        // The two monitors here: a 14" laptop and a 24" screen, both 1920 x 1080.
        assert_eq!(scale_of((1920, 1080), (344, 194)), 1.5);
        assert_eq!(scale_of((1920, 1080), (521, 293)), 1.0);
        assert_eq!(scale_of((1920, 1080), (0, 0)), 1.0);
    }

    /// Reads the real display, nothing more: `cargo test -- --ignored the_start_scale`.
    #[test]
    #[ignore = "needs a display"]
    #[cfg(target_os = "linux")]
    fn the_start_scale() {
        println!("start scale: {:?}", x11::start_scale());
    }
}
