//! Colours and fonts. Two themes, Dark and Light, in the product's colour.
//!
//! The shape is the IDE everybody knows: a quiet frame around a darker (or
//! white) editor, and one colour for what is selected or can be done.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use daedalus_platform::syntax::Token;
use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Shadow, Stroke, TextStyle};

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// The brand's own colours; see `assets/brand`.
pub const NIGHT: Color32 = rgb(0x0b1120);
pub const INK: Color32 = rgb(0x0e1622);
pub const STONE: Color32 = rgb(0xece6d8);
pub const PAPER: Color32 = rgb(0xf5f1e8);
pub const GOLD: Color32 = rgb(0xe8b04b);

/// Corners, from small to round: a list row, a button or field, a menu or dialog, a card.
/// Buttons are rounded rectangles, as in the IDE everybody knows; `R_PILL` stays for chips.
pub const R_ROW: f32 = 4.0;
pub const R_FIELD: f32 = 4.0;
pub const R_POPUP: f32 = 8.0;
pub const R_CARD: f32 = 8.0;
pub const R_PILL: f32 = 4.0;

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub dark: bool,
    /// The frame: toolbar, stripes, tool windows, status bar.
    pub panel: Color32,
    pub editor: Color32,
    /// Lines between areas.
    pub line: Color32,
    /// Menus and dialogs, and their edge.
    pub popup: Color32,
    pub edge: Color32,
    pub text: Color32,
    pub dim: Color32,
    pub faint: Color32,
    pub accent: Color32,
    /// The keyboard focus ring: the product's colour, kept readable on every ground.
    pub focus: Color32,
    /// The accent as text, readable on every ground.
    pub link: Color32,
    pub on_accent: Color32,
    pub selected: Color32,
    pub selected_idle: Color32,
    pub hover: Color32,
    pub pressed: Color32,
    pub field: Color32,
    pub field_edge: Color32,
    pub caret_line: Color32,
    pub text_selection: Color32,
    pub same_word: Color32,
    pub found: Color32,
    pub hint_ground: Color32,
    pub guide: Color32,
    pub line_number: Color32,
    pub green: Color32,
    pub red: Color32,
    pub yellow: Color32,
    pub blue: Color32,
    pub added_ground: Color32,
    pub removed_ground: Color32,
    pub changed_ground: Color32,
    pub scroll: Color32,
}

static PALETTES: OnceLock<[Palette; 2]> = OnceLock::new();
static DARK: AtomicBool = AtomicBool::new(true);

fn palettes() -> &'static [Palette; 2] {
    PALETTES.get_or_init(|| make(rgb(0x5b7bff)))
}

/// The palette in use.
pub fn p() -> &'static Palette {
    &palettes()[usize::from(DARK.load(Ordering::Relaxed))]
}

fn make(accent: Color32) -> [Palette; 2] {
    // The grounds of the IDE everybody knows: a grey frame a step above the editor.
    let (frame, code) = (rgb(0x2b2d30), rgb(0x1e1f22));
    let dark = Palette {
        dark: true,
        panel: frame,
        editor: code,
        line: code,
        popup: frame,
        edge: rgb(0x43454a),
        text: rgb(0xdfe1e5),
        dim: rgb(0x9da0a8),
        faint: rgb(0x6f737a),
        accent: until(accent, code, 3.0, Color32::WHITE),
        // Keyboard focus is shown in the product's colour, as everywhere else.
        focus: until(accent, rgb(0x393b40), 3.0, Color32::WHITE),
        link: until(accent, frame, 4.5, Color32::WHITE),
        on_accent: Color32::WHITE,
        selected: mix(code, accent, 0.36),
        selected_idle: rgb(0x43454a),
        hover: rgb(0x393b40),
        pressed: rgb(0x4e5157),
        field: code,
        field_edge: rgb(0x4e5157),
        caret_line: rgb(0x26282e),
        text_selection: mix(code, accent, 0.38),
        same_word: rgb(0x373b39),
        found: rgb(0x6b5a22),
        hint_ground: frame,
        guide: rgb(0x313438),
        line_number: rgb(0x5a5d63),
        green: rgb(0x5fad65),
        red: rgb(0xdb5c5c),
        yellow: rgb(0xf2c55c),
        blue: rgb(0x548af7),
        added_ground: rgb(0x263b2b),
        removed_ground: rgb(0x43292c),
        changed_ground: rgb(0x26364f),
        scroll: rgb(0x6b6e75),
    };
    let (frame, code) = (rgb(0xf7f8fa), rgb(0xffffff));
    let light = Palette {
        dark: false,
        panel: frame,
        editor: code,
        line: rgb(0xebecf0),
        popup: code,
        edge: rgb(0xd3d5db),
        text: rgb(0x16181d),
        dim: rgb(0x5d6270),
        faint: rgb(0x8c909c),
        accent: until(accent, code, 3.2, INK),
        focus: until(accent, rgb(0xdfe1e5), 3.0, INK),
        link: until(accent, frame, 4.5, INK),
        on_accent: Color32::WHITE,
        selected: mix(code, accent, 0.26),
        selected_idle: rgb(0xdfe1e5),
        hover: rgb(0xe9ebf0),
        pressed: rgb(0xdadce3),
        field: code,
        field_edge: rgb(0xc3c6cf),
        caret_line: rgb(0xf4f7fe),
        text_selection: mix(code, accent, 0.32),
        same_word: rgb(0xe8ebdc),
        found: rgb(0xfce5a6),
        hint_ground: rgb(0xf0f1f4),
        guide: rgb(0xe6e8ec),
        line_number: rgb(0xa6a9b2),
        green: rgb(0x1f7a3a),
        red: rgb(0xc93a3f),
        yellow: rgb(0xb57a00),
        blue: rgb(0x2f62d9),
        added_ground: rgb(0xddf3e0),
        removed_ground: rgb(0xfbe3e3),
        changed_ground: rgb(0xdfe9fd),
        scroll: rgb(0xb0b4bf),
    };
    let on = |a: Color32| {
        if contrast(a, Color32::WHITE) >= 3.0 {
            Color32::WHITE
        } else {
            INK
        }
    };
    [
        Palette {
            on_accent: on(light.accent),
            ..light
        },
        Palette {
            on_accent: on(dark.accent),
            ..dark
        },
    ]
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let m = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

fn luminance(c: Color32) -> f32 {
    let l = |v: u8| {
        let v = f32::from(v) / 255.0;
        if v <= 0.04 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * l(c.r()) + 0.7152 * l(c.g()) + 0.0722 * l(c.b())
}

pub fn contrast(a: Color32, b: Color32) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// Moves `c` towards `to` until it stands out from `ground`.
fn until(c: Color32, ground: Color32, want: f32, to: Color32) -> Color32 {
    (0..=20)
        .map(|i| mix(c, to, i as f32 / 20.0))
        .find(|c| contrast(*c, ground) >= want)
        .unwrap_or(to)
}

pub fn token(t: Token) -> Color32 {
    let dark = p().dark;
    let c = |d: u32, l: u32| rgb(if dark { d } else { l });
    match t {
        Token::Text | Token::Variable | Token::Parameter | Token::Operator | Token::Punctuation => {
            c(0xbcbec4, 0x14161a)
        }
        Token::Keyword => c(0xcf8e6d, 0x0a34b0),
        Token::String => c(0x6aab73, 0x0b7a1e),
        Token::Escape => c(0xcf8e6d, 0x0a34b0),
        Token::Number => c(0x2aacb8, 0x1750eb),
        Token::Comment => c(0x888c95, 0x6a6f7b),
        Token::Function => c(0x56a8f5, 0x00627a),
        Token::Type => c(0xbcbec4, 0x14161a),
        Token::Constant => c(0xc77dbb, 0x871094),
        Token::Property => c(0xc77dbb, 0x871094),
        Token::Tag => c(0xd5b778, 0x0a34b0),
        Token::Attribute => c(0xbababa, 0x174ad4),
        Token::Heading => c(0xcf8e6d, 0x0a34b0),
        Token::Link => c(0x56a8f5, 0x006dcc),
        Token::Strong | Token::Emphasis => c(0xdfe1e5, 0x14161a),
    }
}

/// The sixteen colours of a terminal.
pub fn terminal(i: u8) -> Color32 {
    const DARK: [u32; 16] = [
        0x4e5157, 0xe5636b, 0x6cb872, 0xe0b352, 0x6b9bfa, 0xc48bd1, 0x45b7c4, 0xced0d6, 0x7f838c, 0xf2858b, 0x8bd191,
        0xf2cf73, 0x8fb5ff, 0xd9a6e3, 0x6fd3de, 0xffffff,
    ];
    const LIGHT: [u32; 16] = [
        0x14161a, 0xc2333a, 0x1b7a34, 0x9a6700, 0x2458d0, 0x8a3fa0, 0x0f7583, 0x6c707e, 0x5d6270, 0xd6484f, 0x2b8f46,
        0xad7800, 0x3a70ea, 0xa055b6, 0x1d8c9b, 0x3a3d46,
    ];
    match i {
        0..=15 => rgb(if p().dark { DARK } else { LIGHT }[i as usize]),
        16..=231 => {
            let n = i - 16;
            let v = |n: u8| if n == 0 { 0 } else { 55 + n * 40 };
            Color32::from_rgb(v(n / 36), v(n / 6 % 6), v(n % 6))
        }
        _ => Color32::from_gray(8 + (i - 232) * 10),
    }
}

// ---- fonts ------------------------------------------------------------------

pub fn ui(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("medium".into()))
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

pub fn light(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("light".into()))
}

/// The brand's face (Albert Sans Light), only where the brand speaks: the splash
/// screen and the setup. The interface itself is Inter.
pub fn brand(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("brand".into()))
}

pub fn mono(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}

fn fonts() -> FontDefinitions {
    let mut f = FontDefinitions::empty();
    let mut add = |name: &str, bytes: &'static [u8]| {
        f.font_data.insert(name.into(), Arc::new(FontData::from_static(bytes)));
    };
    add("regular", include_bytes!("../../../assets/fonts/Inter-Regular.ttf"));
    add("medium", include_bytes!("../../../assets/fonts/Inter-Medium.ttf"));
    add("semibold", include_bytes!("../../../assets/fonts/Inter-SemiBold.ttf"));
    add("light", include_bytes!("../../../assets/fonts/Inter-Light.ttf"));
    add("brand", include_bytes!("../../../assets/fonts/AlbertSans-Light.ttf"));
    add(
        "mono",
        include_bytes!("../../../assets/fonts/JetBrainsMono-Regular.ttf"),
    );
    // What the interface font lacks (arrows, Greek, Cyrillic) comes from the code font.
    for (family, name) in [
        (FontFamily::Proportional, "regular"),
        (FontFamily::Name("medium".into()), "medium"),
        (FontFamily::Name("semibold".into()), "semibold"),
        (FontFamily::Name("light".into()), "light"),
        (FontFamily::Name("brand".into()), "brand"),
    ] {
        f.families.insert(family, vec![name.into(), "mono".into()]);
    }
    f.families
        .insert(FontFamily::Monospace, vec!["mono".into(), "regular".into()]);
    f
}

/// Called once, before the first frame.
pub fn install(ctx: &egui::Context, accent: Color32) {
    PALETTES.get_or_init(|| make(accent));
    ctx.set_fonts(fonts());
}

pub fn set_dark(ctx: &egui::Context, dark: bool) {
    DARK.store(dark, Ordering::Relaxed);
    let p = p();
    ctx.set_theme(if dark { egui::Theme::Dark } else { egui::Theme::Light });
    ctx.all_styles_mut(|s| {
        s.text_styles = [
            (TextStyle::Small, ui(12.0)),
            (TextStyle::Body, ui(13.0)),
            (TextStyle::Button, ui(13.0)),
            (TextStyle::Heading, semibold(18.0)),
            (TextStyle::Monospace, mono(13.0)),
        ]
        .into();
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.button_padding = egui::vec2(12.0, 5.0);
        s.spacing.interact_size = egui::vec2(28.0, 26.0);
        s.spacing.menu_margin = Margin::same(6);
        s.spacing.window_margin = Margin::same(0);
        s.spacing.scroll.bar_width = 9.0;
        s.spacing.scroll.floating_width = 5.0;
        s.interaction.tooltip_delay = 0.5;
        s.interaction.selectable_labels = false;
        s.animation_time = 0.08;
        let v = &mut s.visuals;
        v.dark_mode = p.dark;
        v.override_text_color = Some(p.text);
        v.weak_text_color = Some(p.dim);
        v.panel_fill = p.panel;
        v.window_fill = p.popup;
        v.window_stroke = Stroke::new(1.0, p.edge);
        v.window_corner_radius = CornerRadius::same(R_POPUP as u8);
        v.menu_corner_radius = CornerRadius::same(R_FIELD as u8);
        v.extreme_bg_color = p.field;
        v.text_edit_bg_color = Some(p.field);
        v.faint_bg_color = p.hover;
        v.hyperlink_color = p.link;
        v.selection.bg_fill = p.text_selection;
        v.selection.stroke = Stroke::new(1.0, p.focus);
        v.text_cursor.stroke = Stroke::new(1.5, p.text);
        let shadow = Shadow {
            offset: [0, 6],
            blur: 22,
            spread: 0,
            color: Color32::from_black_alpha(if p.dark { 110 } else { 45 }),
        };
        v.popup_shadow = shadow;
        v.window_shadow = shadow;
        for (w, fill, edge) in [
            (&mut v.widgets.noninteractive, p.popup, p.edge),
            (&mut v.widgets.inactive, p.popup, p.field_edge),
            (&mut v.widgets.hovered, p.hover, p.field_edge),
            (&mut v.widgets.active, p.pressed, p.focus),
            (&mut v.widgets.open, p.hover, p.field_edge),
        ] {
            w.bg_fill = fill;
            w.weak_bg_fill = fill;
            w.bg_stroke = Stroke::new(1.0, edge);
            w.fg_stroke = Stroke::new(1.0, p.text);
            w.corner_radius = CornerRadius::same(R_FIELD as u8);
            w.expansion = 0.0;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The theme is one for the whole program.
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn everything_is_readable_in_every_product_colour() {
        let _one = ONE.lock();
        for accent in [0x5b7bff, 0xe08a55, 0x3f5fbf, 0xc4f042, 0xf5d76e, 0x2ba84a, 0xff4f8b] {
            for p in make(rgb(accent)) {
                let name = format!("{accent:x} dark={}", p.dark);
                for ground in [p.panel, p.editor, p.popup, p.selected] {
                    assert!(contrast(p.text, ground) >= 4.5, "text {name}");
                }
                for ground in [p.panel, p.editor, p.popup] {
                    assert!(contrast(p.dim, ground) >= 4.5, "dim {name}");
                    assert!(contrast(p.red, ground) >= 3.0, "red {name}");
                    assert!(contrast(p.green, ground) >= 3.0, "green {name}");
                }
                assert!(contrast(p.link, p.panel) >= 4.4, "link {name}");
                assert!(contrast(p.on_accent, p.accent) >= 3.0, "button {name}");
                for ground in [p.panel, p.editor, p.popup, p.hover] {
                    assert!(contrast(p.focus, ground) >= 3.0, "focus {name}");
                }
            }
        }
    }

    #[test]
    fn code_is_readable() {
        let _one = ONE.lock();
        for dark in [false, true] {
            DARK.store(dark, Ordering::Relaxed);
            for t in [
                Token::Keyword,
                Token::String,
                Token::Comment,
                Token::Number,
                Token::Function,
                Token::Constant,
                Token::Tag,
            ] {
                assert!(contrast(token(t), p().editor) >= 4.4, "{t:?} dark={dark}");
            }
        }
        DARK.store(true, Ordering::Relaxed);
    }
}
