//! Icons from SVG files, drawn sharp at the size and scale they are used.

use std::collections::HashMap;
use std::sync::{LazyLock, RwLock};

use egui::{Color32, ColorImage, Context, Id, Painter, Pos2, Rect, TextureHandle, TextureOptions, pos2, vec2};
use resvg::{tiny_skia, usvg};

use crate::theme;

mod embedded {
    include!(concat!(env!("OUT_DIR"), "/icons.rs"));
}

#[derive(Clone, Copy, Default)]
struct Source {
    /// One colour, given when it is drawn.
    mono: Option<&'static [u8]>,
    light: Option<&'static [u8]>,
    dark: Option<&'static [u8]>,
}

static ICONS: LazyLock<RwLock<HashMap<&'static str, Source>>> = LazyLock::new(|| {
    let mut map: HashMap<&'static str, Source> = HashMap::new();
    for (set, file, bytes) in embedded::ICONS {
        match (*set, file.strip_suffix("_dark")) {
            ("ui", _) => map.entry(file).or_default().mono = Some(bytes),
            (_, Some(name)) => map.entry(name).or_default().dark = Some(bytes),
            (_, None) => map.entry(file).or_default().light = Some(bytes),
        }
    }
    RwLock::new(map)
});

/// Adds a plugin's icon.
pub fn add(key: &'static str, light: &'static [u8], dark: &'static [u8]) {
    if let Ok(mut m) = ICONS.write() {
        let s = m.entry(key).or_default();
        s.light = Some(light);
        s.dark = Some(dark);
    }
}

/// Kinds of code that share an icon.
fn drawn_as(name: &str) -> &str {
    match name {
        "function" | "constructor" => "method",
        "type" | "struct" => "interface",
        "constant" | "value" => "variable",
        "property" => "field",
        "module" => "package",
        "color" => "palette",
        "event" => "lightning",
        _ => name,
    }
}

/// The icons of the pack in use, by name; they take the place of the built-in ones.
static PACK: LazyLock<RwLock<HashMap<String, Source>>> = LazyLock::new(Default::default);

/// Puts a pack of icons in use, by file name (`name_dark` is for dark themes); an
/// empty list goes back to the built-in icons. Icons that cannot be drawn are left
/// out, and their names returned.
pub fn use_pack(files: &[(String, &'static [u8])]) -> Vec<String> {
    let mut map: HashMap<String, Source> = HashMap::new();
    let mut broken = Vec::new();
    for (file, svg) in files {
        let draws = rasterize(svg, (16, 16), false).is_some_and(|i| i.pixels().iter().any(|p| p.a() > 30));
        if !draws {
            broken.push(file.clone());
            continue;
        }
        match file.strip_suffix("_dark") {
            Some(name) => map.entry(name.to_string()).or_default().dark = Some(svg),
            None => map.entry(file.clone()).or_default().light = Some(svg),
        }
    }
    // An icon drawn in the colour it is given stays so; one with its own colours keeps them.
    for s in map.values_mut() {
        let any = s.light.or(s.dark).unwrap_or_default();
        if std::str::from_utf8(any).is_ok_and(|t| t.contains("currentColor")) {
            s.mono = s.light.or(s.dark);
        }
    }
    if let Ok(mut p) = PACK.write() {
        *p = map;
    }
    broken
}

fn from_pack(name: &str) -> Option<Source> {
    PACK.read().ok().and_then(|m| m.get(name).copied())
}

fn source(name: &str) -> Source {
    let name = drawn_as(name);
    if let Some(s) = from_pack(name) {
        return s;
    }
    ICONS.read().ok().and_then(|m| m.get(name).copied()).unwrap_or_default()
}

/// A file's icon: the pack's, if it has one by that key, or the one the plugin gave.
pub fn file(p: &Painter, key: &str, light: &'static [u8], dark: &'static [u8], rect: Rect) {
    let dark_now = theme::p().dark;
    match from_pack(key) {
        Some(s) if s.mono.is_some() => {
            if let Some(svg) = s.mono {
                draw(p, key, svg, rect, Some(theme::p().dim));
            }
        }
        Some(s) => {
            let svg = if dark_now {
                s.dark.or(s.light)
            } else {
                s.light.or(s.dark)
            };
            if let Some(svg) = svg {
                draw(p, key, svg, rect, None);
            }
        }
        None => draw(p, key, if dark_now { dark } else { light }, rect, None),
    }
}

pub fn exists(name: &str) -> bool {
    from_pack(drawn_as(name)).is_some() || ICONS.read().is_ok_and(|m| m.contains_key(drawn_as(name)))
}

/// An icon in one colour.
pub fn mono(p: &Painter, name: &str, center: Pos2, size: f32, color: Color32) {
    let s = source(name);
    if let Some(svg) = s.mono.or(s.light) {
        draw(
            p,
            drawn_as(name),
            svg,
            Rect::from_center_size(center, vec2(size, size)),
            Some(color),
        );
    }
}

/// An icon in its own colours for the theme; a plain one takes `color`.
pub fn color(p: &Painter, name: &str, center: Pos2, size: f32, color: Color32) {
    let s = source(name);
    let own = if theme::p().dark { s.dark.or(s.light) } else { s.light };
    let r = Rect::from_center_size(center, vec2(size, size));
    match (own, s.mono) {
        (Some(svg), _) => draw(p, if theme::p().dark { "dark" } else { "light" }, svg, r, None),
        (None, Some(svg)) => draw(p, name, svg, r, Some(color)),
        _ => {}
    }
}

/// Any SVG in a rectangle. With a colour, its shape is drawn in that colour.
pub fn draw(p: &Painter, key: &str, svg: &'static [u8], rect: Rect, tint: Option<Color32>) {
    let scale = p.pixels_per_point();
    let px = (
        (rect.width() * scale).round() as u32,
        (rect.height() * scale).round() as u32,
    );
    // On whole pixels, or thin lines blur.
    let min = pos2(
        (rect.min.x * scale).round() / scale,
        (rect.min.y * scale).round() / scale,
    );
    let rect = Rect::from_min_size(min, vec2(px.0 as f32 / scale, px.1 as f32 / scale));
    if let Some(t) = texture(p.ctx(), key, svg, px, tint.is_some()) {
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        p.image(t.id(), rect, uv, tint.unwrap_or(Color32::WHITE));
    }
}

fn texture(ctx: &Context, key: &str, svg: &'static [u8], px: (u32, u32), flat: bool) -> Option<TextureHandle> {
    let id = Id::unique(("icon", key, svg.as_ptr() as usize, px, flat));
    if let Some(t) = ctx.data(|d| d.get_temp::<Option<TextureHandle>>(id)) {
        return t;
    }
    let made = rasterize(svg, px, flat).map(|image| ctx.load_texture(key, image, TextureOptions::LINEAR));
    ctx.data_mut(|d| d.insert_temp(id, made.clone()));
    made
}

/// A picture file on the disk (SVG or PNG), such as an app's icon from the system's
/// icon theme, as a texture `px` wide. Read once; `None` if it cannot be drawn.
pub fn file_texture(ctx: &Context, path: &std::path::Path, px: u32) -> Option<TextureHandle> {
    let id = Id::unique(("file icon", path, px));
    if let Some(t) = ctx.data(|d| d.get_temp::<Option<TextureHandle>>(id)) {
        return t;
    }
    let bytes = std::fs::read(path).ok();
    let svg = bytes.map(|b| {
        if path.extension().is_some_and(|e| e == "svg") {
            b
        } else {
            format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{px}\" height=\"{px}\"><image width=\"{px}\" height=\"{px}\" href=\"data:image/png;base64,{}\"/></svg>",
                crate::picture::base64(&b)
            )
            .into_bytes()
        }
    });
    let made = svg
        .and_then(|s| rasterize(&s, (px, px), false))
        .map(|image| ctx.load_texture(path.to_string_lossy(), image, TextureOptions::LINEAR));
    ctx.data_mut(|d| d.insert_temp(id, made.clone()));
    made
}

/// `flat` keeps only the shape, in white.
pub fn rasterize(svg: &[u8], (w, h): (u32, u32), flat: bool) -> Option<ColorImage> {
    let text = std::str::from_utf8(svg).ok()?.replace("currentColor", "#ffffff");
    let tree = usvg::Tree::from_str(&text, &usvg::Options::default()).ok()?;
    let mut map = tiny_skia::Pixmap::new(w, h)?;
    let s = tree.size();
    let k = (w as f32 / s.width()).min(h as f32 / s.height());
    let (dx, dy) = ((w as f32 - s.width() * k) / 2.0, (h as f32 - s.height() * k) / 2.0);
    let at = tiny_skia::Transform::from_scale(k, k).post_translate(dx, dy);
    resvg::render(&tree, at, &mut map.as_mut());
    let size = [w as usize, h as usize];
    Some(if flat {
        let px = map
            .pixels()
            .iter()
            .map(|p| Color32::from_rgba_premultiplied(p.alpha(), p.alpha(), p.alpha(), p.alpha()));
        ColorImage::new(size, px.collect())
    } else {
        ColorImage::from_rgba_premultiplied(size, map.data())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pack_takes_the_place_of_icons_and_broken_ones_are_left_out() {
        const MINE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect x="2" y="2" width="12" height="12" fill="#f00"/></svg>"##;
        const BROKEN: &[u8] = b"<svg";
        let broken = use_pack(&[("search".into(), MINE), ("folder".into(), BROKEN)]);
        assert_eq!(broken, ["folder"]);
        assert_eq!(source("search").light.map(<[u8]>::as_ptr), Some(MINE.as_ptr()));
        assert!(source("search").mono.is_none());
        assert!(source("folder").mono.is_some());
        use_pack(&[]);
        assert!(source("search").mono.is_some());
    }

    #[test]
    fn every_icon_draws_something() {
        for (set, name, svg) in embedded::ICONS {
            let image = rasterize(svg, (16, 16), false).unwrap_or_else(|| panic!("{set}/{name} is broken"));
            assert!(image.pixels().iter().any(|p| p.a() > 60), "{set}/{name} is empty");
        }
    }
}
