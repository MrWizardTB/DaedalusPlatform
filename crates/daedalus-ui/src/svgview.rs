//! An SVG file as code, as the picture it draws, or both side by side, as WebStorm
//! shows it. The picture follows the text as it is typed.

use std::path::Path;

use egui::{Align2, Color32, ColorImage, Id, Rect, Sense, Stroke, TextureHandle, TextureOptions, Ui, pos2, vec2};
use resvg::{tiny_skia, usvg};

use crate::{editor, icons, ide::Ide, theme, widgets};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Mode {
    Code,
    #[default]
    Both,
    Picture,
}

pub fn is_svg(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg"))
}

fn mode_id(path: &Path) -> Id {
    Id::unique(("svg mode", path))
}

/// What was drawn last, for which text and size.
#[derive(Clone)]
struct Drawn {
    version: u64,
    px: [u32; 2],
    picture: Result<(TextureHandle, egui::Vec2), String>,
}

/// The fonts an SVG's text is drawn with: this computer's, and the IDE's own, found
/// once, the first time a picture has text.
fn fonts() -> std::sync::Arc<usvg::fontdb::Database> {
    static FONTS: std::sync::OnceLock<std::sync::Arc<usvg::fontdb::Database>> = std::sync::OnceLock::new();
    FONTS
        .get_or_init(|| {
            let mut db = usvg::fontdb::Database::new();
            db.load_system_fonts();
            db.load_font_data(include_bytes!("../../../assets/fonts/Inter-Regular.ttf").to_vec());
            db.load_font_data(include_bytes!("../../../assets/fonts/JetBrainsMono-Regular.ttf").to_vec());
            let has = |name: &str| db.faces().any(|f| f.families.iter().any(|(n, _)| n == name));
            let first = |names: &[&str], or: &str| {
                names
                    .iter()
                    .find(|n| has(n))
                    .map_or(or.to_string(), |n| (*n).to_string())
            };
            // As browsers on Linux do; a picture that names no font, or one this computer
            // lacks, ends at the serif one.
            let serif = first(
                &["Times New Roman", "Liberation Serif", "Noto Serif", "DejaVu Serif"],
                "Inter",
            );
            let sans = first(&["Arial", "Liberation Sans", "Noto Sans", "DejaVu Sans"], "Inter");
            let mono = first(
                &["DejaVu Sans Mono", "Liberation Mono", "Noto Sans Mono"],
                "JetBrains Mono",
            );
            db.set_serif_family(serif);
            db.set_sans_serif_family(sans);
            db.set_monospace_family(mono);
            std::sync::Arc::new(db)
        })
        .clone()
}

/// How to read an SVG: with the fonts only when it has text, so a picture without
/// any never waits for them.
pub fn options(text: &str) -> usvg::Options<'static> {
    let mut o = usvg::Options::default();
    if text.contains("<text") {
        o.fontdb = fonts();
    }
    o
}

/// The picture an SVG text draws, fitted into `px`, with its own size.
pub fn draw(text: &str, px: [u32; 2]) -> Result<(ColorImage, egui::Vec2), String> {
    let tree = usvg::Tree::from_str(text, &options(text)).map_err(|e| e.to_string())?;
    let s = tree.size();
    let size = vec2(s.width(), s.height());
    let k = (px[0] as f32 / s.width()).min(px[1] as f32 / s.height());
    let (w, h) = (((s.width() * k) as u32).max(1), ((s.height() * k) as u32).max(1));
    let mut map = tiny_skia::Pixmap::new(w, h).ok_or("It has no size.")?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(k, k), &mut map.as_mut());
    Ok((
        ColorImage::from_rgba_premultiplied([w as usize, h as usize], map.data()),
        size,
    ))
}

/// The editor of an SVG file, in `body`, in the chosen mode.
pub fn show(ui: &mut Ui, e: &mut editor::Editor, ide: &mut Ide, body: Rect) {
    let id = mode_id(&e.path);
    let mut mode: Mode = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    let (code, picture) = match mode {
        Mode::Code => (Some(body), None),
        Mode::Picture => (None, Some(body)),
        Mode::Both => {
            let mid = (body.center().x).round();
            (
                Some(Rect::from_min_max(body.min, pos2(mid, body.bottom()))),
                Some(Rect::from_min_max(pos2(mid + 1.0, body.top()), body.max)),
            )
        }
    };
    if let Some(r) = code {
        editor::show(ui, e, ide, r);
    }
    let p = theme::p();
    if let Some(r) = picture {
        if code.is_some() {
            ui.painter()
                .vline(r.left() - 0.5, body.y_range(), Stroke::new(1.0, p.line));
        }
        let head = Rect::from_min_max(r.min, pos2(r.right(), r.top() + 30.0));
        ui.painter().rect_filled(head, 0.0, p.panel);
        ui.painter()
            .hline(head.x_range(), head.bottom() - 0.5, Stroke::new(1.0, p.line));
        let room = Rect::from_min_max(pos2(r.left(), head.bottom()), r.max).shrink(24.0);
        let drawn = picture_of(ui, e, room);
        let label = match &drawn {
            Ok((_, size)) => format!("Preview   {} × {}", size.x.round(), size.y.round()),
            Err(_) => "Preview".into(),
        };
        widgets::text(
            ui.painter(),
            pos2(head.left() + 12.0, head.center().y),
            Align2::LEFT_CENTER,
            &label,
            theme::ui(12.0),
            p.dim,
            head.width() - 110.0,
        );
        switch(ui, &mut mode, pos2(head.right() - 8.0, head.center().y), e.view);
        ui.painter()
            .rect_filled(Rect::from_min_max(pos2(r.left(), head.bottom()), r.max), 0.0, p.editor);
        match drawn {
            Ok((t, _)) => {
                let size = t.resolution_vec2() / ui.ctx().pixels_per_point();
                let at = Rect::from_center_size(room.center(), size);
                checks(ui, at);
                ui.painter().image(
                    t.id(),
                    at,
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
            Err(why) => {
                let c = room.center();
                ui.painter().text(
                    c - vec2(0.0, 12.0),
                    Align2::CENTER_CENTER,
                    "The picture cannot be drawn",
                    theme::medium(14.0),
                    p.text,
                );
                let mut job = egui::text::LayoutJob::simple(why.clone(), theme::ui(12.0), p.dim, room.width() - 32.0);
                job.halign = egui::Align::Center;
                let galley = ui.painter().layout_job(job);
                ui.painter().galley(pos2(c.x, c.y + 4.0), galley, p.dim);
            }
        }
    } else {
        // Only the code: the switch stays in the corner below, to bring the picture back.
        let at = pos2(body.right() - 22.0, body.bottom() - 22.0);
        let back = Rect::from_center_size(at - vec2(36.0, 0.0), vec2(104.0, 28.0));
        ui.painter().rect(
            back,
            theme::R_FIELD,
            p.panel,
            Stroke::new(1.0, p.line),
            egui::StrokeKind::Inside,
        );
        switch(ui, &mut mode, pos2(back.right() - 4.0, back.center().y), e.view);
    }
    ui.data_mut(|d| d.insert_temp(id, mode));
}

/// Code, both, picture: three buttons ending at `right`.
fn switch(ui: &mut Ui, mode: &mut Mode, right: egui::Pos2, view: u64) {
    let p = theme::p();
    let all = [
        (Mode::Code, "text", "Code only"),
        (Mode::Both, "split", "Code and preview"),
        (Mode::Picture, "image", "Preview only"),
    ];
    for (n, (m, icon, tip)) in all.into_iter().enumerate() {
        let c = pos2(right.x - 14.0 - (2 - n) as f32 * 30.0, right.y);
        let r = Rect::from_center_size(c, vec2(26.0, 24.0));
        let resp = ui.interact(r, Id::unique(("svg switch", view, n)), Sense::click());
        let on = *mode == m;
        if on || resp.hovered() {
            ui.painter().rect_filled(r, 5.0, if on { p.pressed } else { p.hover });
        }
        icons::mono(ui.painter(), icon, c, 15.0, if on { p.text } else { p.dim });
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, tip));
        if resp.on_hover_text(tip).clicked() {
            *mode = m;
        }
    }
}

/// Squares behind the picture, so what is clear in it shows as clear.
fn checks(ui: &Ui, r: Rect) {
    let p = theme::p();
    let paint = ui.painter().with_clip_rect(r);
    paint.rect_filled(r, 0.0, theme::mix(p.editor, Color32::WHITE, 0.06));
    let step = 8.0;
    let (cols, rows) = ((r.width() / step).ceil() as i32, (r.height() / step).ceil() as i32);
    let other = theme::mix(p.editor, Color32::WHITE, 0.12);
    for y in 0..rows {
        for x in 0..cols {
            if (x + y) % 2 == 0 {
                let at = pos2(r.left() + x as f32 * step, r.top() + y as f32 * step);
                paint.rect_filled(Rect::from_min_size(at, vec2(step, step)), 0.0, other);
            }
        }
    }
}

/// The picture of the text as it is now, drawn again when the text or the room changes.
fn picture_of(ui: &Ui, e: &editor::Editor, room: Rect) -> Result<(TextureHandle, egui::Vec2), String> {
    let ppp = ui.ctx().pixels_per_point();
    let px = [
        ((room.width().max(16.0) * ppp) as u32).min(4096),
        ((room.height().max(16.0) * ppp) as u32).min(4096),
    ];
    let id = Id::unique(("svg picture", &e.path, e.view));
    let version = e.buffer.version();
    if let Some(d) = ui.data(|d| d.get_temp::<Drawn>(id))
        && d.version == version
        && d.px == px
    {
        return d.picture;
    }
    let picture = draw(&e.buffer.rope().to_string(), px).map(|(image, size)| {
        let t = ui
            .ctx()
            .load_texture(format!("svg {}", e.path.display()), image, TextureOptions::LINEAR);
        (t, size)
    });
    ui.data_mut(|d| {
        d.insert_temp(
            id,
            Drawn {
                version,
                px,
                picture: picture.clone(),
            },
        )
    });
    picture
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_in_a_picture_is_drawn() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 60"><text x="10" y="45" font-size="40" font-family="Arial" fill="#000">Shop</text></svg>"##;
        let (image, size) = draw(svg, [200, 200]).unwrap();
        assert_eq!((image.resolution(), size), ([200, 60], vec2(200.0, 60.0)));
        let inked = image.pixels().iter().filter(|c| c.a() > 0).count();
        assert!(inked > 300, "the word is drawn: {inked} pixels");
    }

    #[test]
    fn a_picture_is_fitted_and_a_broken_one_says_why() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="12"><rect width="24" height="12" fill="#f00"/></svg>"##;
        let (image, size) = draw(svg, [200, 200]).expect("drawn");
        assert_eq!(size, vec2(24.0, 12.0));
        assert_eq!(image.resolution(), [200, 100], "fitted, as wide as it was");
        assert_eq!(image.pixels()[0], Color32::from_rgb(255, 0, 0));
        assert!(draw("<svg", [10, 10]).is_err());
    }
}
