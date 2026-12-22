//! The splash screen: the brand while the IDE starts. Drawn, not a picture, so it is
//! as sharp at twice the size (1280 × 800 pixels on a HiDPI screen) as at 640 × 400.

use egui::text::{LayoutJob, TextFormat};
use egui::{Align2, Color32, Painter, Rect, Stroke, StrokeKind, pos2, vec2};

use crate::brand::{Maze, wordmark};
use crate::{icons, theme};

/// The window's size while it shows the splash, in points.
pub const SIZE: [f32; 2] = [640.0, 400.0];

// The grounds and lines of the brand site.
pub(crate) const GROUND: Color32 = Color32::from_rgb(0x15, 0x16, 0x18);
pub(crate) const RAISED: Color32 = Color32::from_rgb(0x2c, 0x2d, 0x31);
pub(crate) const LINE: Color32 = Color32::from_rgb(0x3b, 0x3d, 0x43);
pub(crate) const SOFT: Color32 = Color32::from_rgb(0xc3, 0xc5, 0xca);

pub struct Words<'a> {
    pub name: &'a str,
    pub version: &'a str,
    pub about: &'a str,
    pub tile: &'static [u8],
    /// What is being done now.
    pub step: &'a str,
}

/// Draws the splash over `screen`. `done` (0 to 1) is how far the start has come: the
/// thread finds its way through the maze as it does, and the bar under it fills.
pub fn draw(p: &Painter, screen: Rect, w: &Words, done: f32) {
    use std::sync::LazyLock;
    static MAZE: LazyLock<Maze> = LazyLock::new(|| Maze::new(13, 15, 11));
    p.rect_filled(screen, 0.0, GROUND);
    p.rect_stroke(screen, 0.0, Stroke::new(1.0, LINE), StrokeKind::Inside);
    let o = screen.min;
    // The maze on the right, its thread in gold: gold is kept for the thread.
    let maze = Rect::from_min_max(
        o + vec2(340.0, 36.0),
        o + vec2(screen.width() - 36.0, screen.height() - 76.0),
    );
    MAZE.draw_with(p, maze, Stroke::new(1.5, RAISED), 2.5, ease(done));

    let tile = Rect::from_min_size(o + vec2(40.0, 40.0), vec2(48.0, 48.0));
    icons::draw(p, "tile", w.tile, tile, None);
    wordmark(p, o + vec2(40.0, 112.0), 24.0, Color32::WHITE);
    // The product, as the site writes its headings: light, in capitals, a little apart.
    let product = w.name.trim_start_matches("Daedalus").trim().to_uppercase();
    let size = 42.0;
    let mut job = LayoutJob::default();
    job.append(
        &product,
        0.0,
        TextFormat {
            font_id: theme::brand(size),
            color: Color32::WHITE,
            extra_letter_spacing: size * 0.035,
            ..TextFormat::default()
        },
    );
    let g = p.layout_job(job);
    let h = g.size().y;
    p.galley(o + vec2(38.0, 146.0), g, Color32::WHITE);
    p.text(
        o + vec2(40.0, 146.0 + h + 6.0),
        Align2::LEFT_TOP,
        w.version,
        theme::ui(13.0),
        SOFT,
    );
    let about = p.layout(w.about.to_owned(), theme::ui(12.5), SOFT.gamma_multiply(0.8), 250.0);
    p.galley(o + vec2(40.0, 146.0 + h + 34.0), about, SOFT);

    // What it is doing, and the bar.
    let foot = screen.bottom() - 40.0;
    p.text(
        pos2(o.x + 40.0, foot - 14.0),
        Align2::LEFT_CENTER,
        w.step,
        theme::ui(12.0),
        SOFT,
    );
    let track = Rect::from_min_max(pos2(o.x + 40.0, foot), pos2(screen.right() - 40.0, foot + 2.0));
    p.rect_filled(track, 1.0, RAISED);
    let filled = Rect::from_min_size(track.min, vec2(track.width() * done.clamp(0.0, 1.0), track.height()));
    p.rect_filled(filled, 1.0, Color32::WHITE);
}

fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t) * (1.0 - t)
}
