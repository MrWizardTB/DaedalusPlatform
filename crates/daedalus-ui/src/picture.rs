//! A picture in a tab.

use std::path::Path;

use egui::{Align2, ColorImage, Rect, Sense, TextureHandle, TextureOptions, Ui, pos2, vec2};

use crate::{icons, theme, widgets};

const MAX_SIZE: u64 = 40 * 1024 * 1024;

pub struct Picture {
    bytes: Vec<u8>,
    kind: &'static str,
    size: (u32, u32),
    zoom: Option<f32>,
    shown: Option<TextureHandle>,
    failed: bool,
}

/// What it is, by its first bytes, with its width and height.
fn look(b: &[u8]) -> Option<(&'static str, (u32, u32))> {
    let be = |i: usize| Some(u32::from(*b.get(i)?) << 8 | u32::from(*b.get(i + 1)?));
    let le = |i: usize| Some(u32::from(*b.get(i + 1)?) << 8 | u32::from(*b.get(i)?));
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some(("png", ((be(16)? << 16) | be(18)?, (be(20)? << 16) | be(22)?)));
    }
    if b.starts_with(b"GIF8") {
        return Some(("gif", (le(6)?, le(8)?)));
    }
    if b.starts_with(b"\xff\xd8") {
        // The size stands in the frame header, after some other parts.
        let mut i = 2;
        while i + 9 < b.len() {
            if b[i] != 0xff {
                return None;
            }
            let m = b[i + 1];
            if matches!(m, 0xc0..=0xcf) && !matches!(m, 0xc4 | 0xc8 | 0xcc) {
                return Some(("jpeg", (be(i + 7)?, be(i + 5)?)));
            }
            i += 2 + be(i + 2)? as usize;
        }
        return None;
    }
    if b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP") {
        let size = match b.get(12..16)? {
            b"VP8X" => (
                1 + (le(24)? | u32::from(*b.get(26)?) << 16),
                1 + (le(27)? | u32::from(*b.get(29)?) << 16),
            ),
            b"VP8L" => {
                let v = le(21)? | le(23)? << 16;
                (1 + (v & 0x3fff), 1 + (v >> 14 & 0x3fff))
            }
            _ => (le(26)? & 0x3fff, le(28)? & 0x3fff),
        };
        return Some(("webp", size));
    }
    None
}

pub(crate) fn base64(b: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(b.len() * 4 / 3 + 4);
    for c in b.chunks(3) {
        let n = u32::from(c[0]) << 16
            | u32::from(c.get(1).copied().unwrap_or(0)) << 8
            | u32::from(c.get(2).copied().unwrap_or(0));
        for i in 0..4 {
            if i <= c.len() {
                out.push(LETTERS[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// A picture file (PNG, JPEG, GIF, WebP or SVG) small enough to fit `most` pixels each
/// way, in its own shape, with its own width and height. Made again when the file
/// changes. A drawing (SVG) is scaled to fit; a photo is never made larger.
pub fn thumbnail(ctx: &egui::Context, path: &Path, most: u32) -> Option<(TextureHandle, (u32, u32))> {
    let stamp = path.metadata().and_then(|m| m.modified()).ok();
    let id = egui::Id::unique(("thumbnail", path, most, stamp));
    if let Some(t) = ctx.data(|d| d.get_temp::<Option<(TextureHandle, (u32, u32))>>(id)) {
        return t;
    }
    let made = (|| {
        let drawing = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg"));
        let (svg, size, k) = if drawing {
            if path.metadata().ok()?.len() > MAX_SIZE {
                return None;
            }
            let b = std::fs::read(path).ok()?;
            let s = resvg::usvg::Tree::from_data(&b, &resvg::usvg::Options::default())
                .ok()?
                .size();
            let size = (s.width().round().max(1.0) as u32, s.height().round().max(1.0) as u32);
            (b, size, most as f32 / size.0.max(size.1) as f32)
        } else {
            let p = Picture::open(path)?;
            let (w, h) = p.size;
            let svg = format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\"><image width=\"{w}\" height=\"{h}\" href=\"data:image/{};base64,{}\"/></svg>",
                p.kind,
                base64(&p.bytes)
            );
            (svg.into_bytes(), p.size, (most as f32 / w.max(h) as f32).min(1.0))
        };
        let px = (
            ((size.0 as f32 * k).round() as u32).max(1),
            ((size.1 as f32 * k).round() as u32).max(1),
        );
        let image = icons::rasterize(&svg, px, false)?;
        Some((
            ctx.load_texture(path.to_string_lossy(), image, TextureOptions::LINEAR),
            size,
        ))
    })();
    ctx.data_mut(|d| d.insert_temp(id, made.clone()));
    made
}

impl Picture {
    pub fn open(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_lowercase();
        let known = ["png", "jpg", "jpeg", "gif", "webp"].contains(&ext.as_str());
        if !known || path.metadata().ok()?.len() > MAX_SIZE {
            return None;
        }
        let bytes = std::fs::read(path).ok()?;
        let (kind, size) = look(&bytes).filter(|l| l.1.0 > 0 && l.1.1 > 0)?;
        Some(Self {
            bytes,
            kind,
            size,
            zoom: None,
            shown: None,
            failed: false,
        })
    }

    /// The SVG renderer reads all these kinds, so a picture is put into one.
    fn decode(&self) -> Option<ColorImage> {
        let (w, h) = self.size;
        let k = (4096.0 / w.max(h) as f32).min(1.0);
        let px = (((w as f32 * k) as u32).max(1), ((h as f32 * k) as u32).max(1));
        let data = base64(&self.bytes);
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\"><image width=\"{w}\" height=\"{h}\" href=\"data:image/{};base64,{data}\"/></svg>",
            self.kind
        );
        icons::rasterize(svg.as_bytes(), px, false)
    }

    pub fn show(&mut self, ui: &mut Ui, rect: Rect) {
        let p = theme::p();
        ui.painter().rect_filled(rect, 0.0, p.editor);
        if self.shown.is_none() && !self.failed {
            match self.decode() {
                Some(i) => self.shown = Some(ui.ctx().load_texture("picture", i, TextureOptions::LINEAR)),
                None => self.failed = true,
            }
        }
        let Some(t) = &self.shown else {
            widgets::empty(ui, "This picture cannot be shown", "");
            return;
        };
        let bar = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 28.0), rect.max);
        let room = Rect::from_min_max(rect.min, bar.right_top()).shrink(24.0);
        let size = vec2(self.size.0 as f32, self.size.1 as f32);
        let fit = (room.width() / size.x).min(room.height() / size.y).clamp(0.01, 1.0);
        let r = ui.interact(rect, ui.scope_id().with("picture"), Sense::click());
        let turn = if r.hovered() {
            ui.input(egui::InputState::smooth_scroll_delta).y
        } else {
            0.0
        };
        if turn != 0.0 {
            self.zoom = Some((self.zoom.unwrap_or(fit) * (turn / 300.0).exp()).clamp(0.05, 16.0));
        }
        if r.double_clicked() {
            self.zoom = if self.zoom.is_none() { Some(1.0) } else { None };
        }
        let k = self.zoom.unwrap_or(fit);
        let at = Rect::from_center_size(room.center(), size * k);
        let q = ui
            .painter()
            .with_clip_rect(Rect::from_min_max(rect.min, bar.right_top()));
        // Squares show where it lets the ground through.
        let seen = at.intersect(q.clip_rect());
        q.rect_filled(seen, 0.0, theme::mix(p.editor, p.text, 0.06));
        let side = 10.0;
        let (cols, rows) = ((seen.width() / side) as usize + 1, (seen.height() / side) as usize + 1);
        let inner = q.with_clip_rect(seen);
        for y in 0..rows.min(400) {
            for x in (y % 2..cols.min(600)).step_by(2) {
                let c = seen.min + vec2(x as f32 * side, y as f32 * side);
                inner.rect_filled(
                    Rect::from_min_size(c, vec2(side, side)),
                    0.0,
                    theme::mix(p.editor, p.text, 0.12),
                );
            }
        }
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        q.image(t.id(), at, uv, egui::Color32::WHITE);
        let kb = self.bytes.len().div_ceil(1024);
        let words = format!(
            "{} × {}   {}   {kb} KB   {:.0} %",
            self.size.0,
            self.size.1,
            self.kind.to_uppercase(),
            k * 100.0
        );
        ui.painter().text(
            bar.left_center() + vec2(16.0, 0.0),
            Align2::LEFT_CENTER,
            words,
            theme::ui(12.0),
            p.dim,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_read_and_drawn() {
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"M"), "TQ==");
        let brand = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../DaedalusWeb/brand/daedalus-64.png");
        if let Some(p) = Picture::open(&brand) {
            assert_eq!((p.kind, p.size), ("png", (64, 64)));
            let i = p.decode().expect("draws");
            assert!(i.pixels().iter().any(|c| c.a() > 200), "is not empty");
        }
        assert!(look(b"no picture").is_none());
        assert_eq!(look(b"GIF89a\x02\x00\x03\x00"), Some(("gif", (2, 3))));
    }
}
