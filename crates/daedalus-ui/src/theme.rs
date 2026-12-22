//! Colours and fonts.
//!
//! A theme is a file of named colours (see `daedalus_platform::themes`): the
//! built-in ones are in `assets/themes`, plugins and the user add more. What a
//! file leaves out comes from Dark or Light, and the colours of what is selected
//! come from the accent. The toolbar and the editor may have their own colours:
//! code draws inside [`on`], which makes [`p`] give that part's palette.

use std::cell::Cell;
use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, RwLock};

use daedalus_platform::syntax::Token;
use daedalus_platform::themes::{self, Part, ThemeFile};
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

/// The palette's colours, each with the name a theme file gives it.
macro_rules! palette {
    ($($(#[$doc:meta])* $field:ident),* $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub struct Palette {
            /// Drawn on dark grounds: icons and pictures take their dark kind.
            pub dark: bool,
            $($(#[$doc])* pub $field: Color32,)*
        }

        impl Palette {
            pub const NAMES: &[&str] = &[$(stringify!($field)),*];

            pub fn get(&self, name: &str) -> Option<Color32> {
                match name {
                    $(stringify!($field) => Some(self.$field),)*
                    _ => None,
                }
            }

            /// `false` if there is no colour by that name.
            pub fn set(&mut self, name: &str, c: Color32) -> bool {
                match name {
                    $(stringify!($field) => {
                        self.$field = c;
                        true
                    })*
                    _ => false,
                }
            }
        }
    };
}

palette! {
    /// The frame: toolbar, stripes, tool windows, status bar.
    panel,
    editor,
    /// Lines between areas.
    line,
    /// Menus and dialogs, and their edge.
    popup,
    edge,
    text,
    dim,
    faint,
    accent,
    /// The keyboard focus ring: the product's colour, kept readable on every ground.
    focus,
    /// The accent as text, readable on every ground.
    link,
    on_accent,
    selected,
    selected_idle,
    hover,
    pressed,
    field,
    field_edge,
    caret_line,
    text_selection,
    same_word,
    found,
    hint_ground,
    guide,
    line_number,
    green,
    red,
    yellow,
    blue,
    added_ground,
    removed_ground,
    changed_ground,
    scroll,
}

/// The kinds of code a theme colours, by the names its file gives them.
pub const KINDS: [(&str, Token); 20] = [
    ("text", Token::Text),
    ("keyword", Token::Keyword),
    ("string", Token::String),
    ("escape", Token::Escape),
    ("number", Token::Number),
    ("comment", Token::Comment),
    ("function", Token::Function),
    ("type", Token::Type),
    ("constant", Token::Constant),
    ("property", Token::Property),
    ("variable", Token::Variable),
    ("parameter", Token::Parameter),
    ("tag", Token::Tag),
    ("attribute", Token::Attribute),
    ("operator", Token::Operator),
    ("punctuation", Token::Punctuation),
    ("heading", Token::Heading),
    ("link", Token::Link),
    ("strong", Token::Strong),
    ("emphasis", Token::Emphasis),
];

fn kind(t: Token) -> usize {
    KINDS.iter().position(|(_, k)| *k == t).unwrap_or(0)
}

/// The themes that come with the platform: id and file.
pub const BUILT_IN: [(&str, &str); 4] = [
    ("dark", include_str!("../../../assets/themes/dark.toml")),
    ("light", include_str!("../../../assets/themes/light.toml")),
    (
        "light-dark-toolbar",
        include_str!("../../../assets/themes/light-dark-toolbar.toml"),
    ),
    (
        "high-contrast",
        include_str!("../../../assets/themes/high-contrast.toml"),
    ),
];

/// A theme made into colours.
#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub id: String,
    pub name: String,
    pub ui: Palette,
    pub toolbar: Palette,
    pub editor: Palette,
    pub code: [Color32; KINDS.len()],
    pub terminal: [Color32; 16],
}

/// Where something is drawn: each part may have its own palette.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    Ui,
    Toolbar,
    Editor,
}

thread_local! {
    static SURFACE: Cell<Surface> = const { Cell::new(Surface::Ui) };
}

static PRODUCT: AtomicU32 = AtomicU32::new(0x5b7bff);
static GENERATION: AtomicU64 = AtomicU64::new(0);
static CURRENT: LazyLock<RwLock<&'static Theme>> =
    LazyLock::new(|| RwLock::new(Box::leak(Box::new(built_in("dark", None)))));

fn current() -> &'static Theme {
    *CURRENT.read().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The palette in use where the code draws now.
pub fn p() -> &'static Palette {
    let t = current();
    match SURFACE.get() {
        Surface::Ui => &t.ui,
        Surface::Toolbar => &t.toolbar,
        Surface::Editor => &t.editor,
    }
}

/// The theme in use.
pub fn theme() -> &'static Theme {
    current()
}

/// Changes each time the theme does: for what keeps colours between frames.
pub fn generation() -> u64 {
    GENERATION.load(Ordering::Relaxed)
}

/// Until it is dropped, [`p`] gives the palette of `s`.
#[must_use]
pub struct On(Surface);

impl Drop for On {
    fn drop(&mut self) {
        SURFACE.set(self.0);
    }
}

pub fn on(s: Surface) -> On {
    On(SURFACE.replace(s))
}

/// Gives `ui` the look of the palette of where it draws now, for egui's own widgets.
pub fn restyle(ui: &mut egui::Ui) {
    style(ui.style_mut(), p());
}

fn product() -> Color32 {
    rgb(PRODUCT.load(Ordering::Relaxed))
}

// ---- making a theme ---------------------------------------------------------

/// The grounds and text of Dark or Light; the accent's colours come after.
fn base(dark: bool) -> Palette {
    if dark {
        // The grounds of the IDE everybody knows: a grey frame a step above the editor.
        let (frame, code) = (rgb(0x2b2d30), rgb(0x1e1f22));
        Palette {
            dark: true,
            panel: frame,
            editor: code,
            line: code,
            popup: frame,
            edge: rgb(0x43454a),
            text: rgb(0xdfe1e5),
            dim: rgb(0x9da0a8),
            faint: rgb(0x6f737a),
            accent: Color32::PLACEHOLDER,
            focus: Color32::PLACEHOLDER,
            link: Color32::PLACEHOLDER,
            on_accent: Color32::WHITE,
            selected: Color32::PLACEHOLDER,
            selected_idle: rgb(0x43454a),
            hover: rgb(0x393b40),
            pressed: rgb(0x4e5157),
            field: code,
            field_edge: rgb(0x4e5157),
            caret_line: rgb(0x26282e),
            text_selection: Color32::PLACEHOLDER,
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
        }
    } else {
        let (frame, code) = (rgb(0xf7f8fa), rgb(0xffffff));
        Palette {
            dark: false,
            panel: frame,
            editor: code,
            line: rgb(0xebecf0),
            popup: code,
            edge: rgb(0xd3d5db),
            text: rgb(0x16181d),
            dim: rgb(0x5d6270),
            faint: rgb(0x8c909c),
            accent: Color32::PLACEHOLDER,
            focus: Color32::PLACEHOLDER,
            link: Color32::PLACEHOLDER,
            on_accent: Color32::WHITE,
            selected: Color32::PLACEHOLDER,
            selected_idle: rgb(0xdfe1e5),
            hover: rgb(0xe9ebf0),
            pressed: rgb(0xdadce3),
            field: code,
            field_edge: rgb(0xc3c6cf),
            caret_line: rgb(0xf4f7fe),
            text_selection: Color32::PLACEHOLDER,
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
        }
    }
}

/// The colours that come from the accent, made readable on the palette's grounds;
/// those in `given` were set by the theme and stay.
fn derive(p: &mut Palette, accent: Color32, given: &HashSet<&str>) {
    let dark = p.dark;
    let to = if dark { Color32::WHITE } else { INK };
    let a = until(accent, p.editor, if dark { 3.0 } else { 3.2 }, to);
    let made = [
        ("accent", a),
        // Keyboard focus is shown in the product's colour, as everywhere else.
        (
            "focus",
            until(accent, if dark { p.hover } else { p.selected_idle }, 3.0, to),
        ),
        ("link", until(accent, p.panel, 4.5, to)),
        ("selected", mix(p.editor, accent, if dark { 0.36 } else { 0.26 })),
        ("text_selection", mix(p.editor, accent, if dark { 0.38 } else { 0.32 })),
    ];
    for (name, c) in made {
        if !given.contains(name) {
            p.set(name, c);
        }
    }
    if !given.contains("on_accent") {
        p.on_accent = if contrast(p.accent, Color32::WHITE) >= 3.0 {
            Color32::WHITE
        } else {
            INK
        };
    }
}

fn color(name: &str, value: &str, problems: &mut Vec<String>) -> Option<Color32> {
    let c = themes::parse_hex(value).map(|[r, g, b, a]| Color32::from_rgba_unmultiplied(r, g, b, a));
    if c.is_none() {
        problems.push(format!("{name} = \"{value}\" is not a colour (#rrggbb)"));
    }
    c
}

fn palette(dark: bool, colors: &BTreeMap<String, String>, accent: Color32, problems: &mut Vec<String>) -> Palette {
    let mut p = base(dark);
    let mut given = HashSet::new();
    for (name, value) in colors {
        if let Some(c) = color(name, value, problems) {
            if p.set(name, c) {
                given.insert(name.as_str());
            } else {
                problems.push(format!("there is no colour called {name}"));
            }
        }
    }
    derive(&mut p, accent, &given);
    p
}

fn code_of(dark: bool) -> [Color32; KINDS.len()] {
    KINDS.map(|(_, t)| {
        let c = |d: u32, l: u32| rgb(if dark { d } else { l });
        match t {
            Token::Text | Token::Variable | Token::Parameter | Token::Operator | Token::Punctuation => {
                c(0xbcbec4, 0x14161a)
            }
            Token::Keyword | Token::Escape | Token::Heading => c(0xcf8e6d, 0x0a34b0),
            Token::String => c(0x6aab73, 0x0b7a1e),
            Token::Number => c(0x2aacb8, 0x1750eb),
            Token::Comment => c(0x888c95, 0x6a6f7b),
            Token::Function => c(0x56a8f5, 0x00627a),
            Token::Type => c(0xbcbec4, 0x14161a),
            Token::Constant | Token::Property => c(0xc77dbb, 0x871094),
            Token::Tag => c(0xd5b778, 0x0a34b0),
            Token::Attribute => c(0xbababa, 0x174ad4),
            Token::Link => c(0x56a8f5, 0x006dcc),
            Token::Strong | Token::Emphasis => c(0xdfe1e5, 0x14161a),
        }
    })
}

fn terminal_of(dark: bool) -> [Color32; 16] {
    const DARK: [u32; 16] = [
        0x4e5157, 0xe5636b, 0x6cb872, 0xe0b352, 0x6b9bfa, 0xc48bd1, 0x45b7c4, 0xced0d6, 0x7f838c, 0xf2858b, 0x8bd191,
        0xf2cf73, 0x8fb5ff, 0xd9a6e3, 0x6fd3de, 0xffffff,
    ];
    const LIGHT: [u32; 16] = [
        0x14161a, 0xc2333a, 0x1b7a34, 0x9a6700, 0x2458d0, 0x8a3fa0, 0x0f7583, 0x6c707e, 0x5d6270, 0xd6484f, 0x2b8f46,
        0xad7800, 0x3a70ea, 0xa055b6, 0x1d8c9b, 0x3a3d46,
    ];
    (if dark { DARK } else { LIGHT }).map(rgb)
}

/// Changes code colours by kind ("keyword" = "#cc7832").
pub fn recolor_code(code: &mut [Color32; KINDS.len()], colors: &BTreeMap<String, String>, problems: &mut Vec<String>) {
    for (name, value) in colors {
        match KINDS.iter().position(|(k, _)| k == name) {
            Some(i) => {
                if let Some(c) = color(name, value, problems) {
                    code[i] = c;
                }
            }
            None => problems.push(format!("there is no kind of code called {name}")),
        }
    }
}

/// A theme file made into colours. `accent` is the user's; without it the theme's,
/// then the product's. What cannot be read is told in the list, and left as the base.
pub fn build(id: &str, file: &ThemeFile, accent: Option<Color32>) -> (Theme, Vec<String>) {
    let mut problems = Vec::new();
    let dark = file.base != "light";
    let accent = accent
        .or_else(|| {
            (!file.accent.is_empty())
                .then(|| color("accent", &file.accent, &mut problems))
                .flatten()
        })
        .unwrap_or_else(product);
    let ui = palette(dark, &file.colors, accent, &mut problems);
    let toolbar = file.toolbar.as_ref().map_or(ui, |t| {
        let dark = if t.base.is_empty() { dark } else { t.base != "light" };
        palette(dark, &t.colors, accent, &mut problems)
    });
    let mut code = code_of(dark);
    recolor_code(&mut code, &file.code, &mut problems);
    let mut terminal = terminal_of(dark);
    if file.terminal.len() == 16 {
        for (i, v) in file.terminal.iter().enumerate() {
            if let Some(c) = color("terminal", v, &mut problems) {
                terminal[i] = c;
            }
        }
    } else if !file.terminal.is_empty() {
        problems.push(format!("terminal has {} colours; it needs 16", file.terminal.len()));
    }
    let theme = Theme {
        id: id.to_string(),
        name: file.name.clone(),
        ui,
        toolbar,
        editor: ui,
        code,
        terminal,
    };
    (theme, problems)
}

/// A built-in theme, in the product's colour or `accent`.
pub fn built_in(id: &str, accent: Option<Color32>) -> Theme {
    let text = BUILT_IN
        .iter()
        .find(|(i, _)| *i == id)
        .map_or(BUILT_IN[0].1, |(_, t)| t);
    let file = ThemeFile::parse(text).unwrap_or_default();
    build(id, &file, accent).0
}

/// The editor in the colours of another theme (a colour scheme).
pub fn with_scheme(theme: &mut Theme, scheme: &Theme) {
    theme.editor = scheme.ui;
    theme.code = scheme.code;
}

/// The theme as a file, every colour written out: it reads back the same.
pub fn export(theme: &Theme) -> ThemeFile {
    let names = |p: &Palette| {
        Palette::NAMES
            .iter()
            .filter_map(|n| Some((n.to_string(), hex(p.get(n)?))))
            .collect::<BTreeMap<_, _>>()
    };
    let base = |p: &Palette| if p.dark { "dark" } else { "light" }.to_string();
    ThemeFile {
        name: theme.name.clone(),
        base: base(&theme.ui),
        accent: String::new(),
        colors: names(&theme.ui),
        code: KINDS
            .iter()
            .zip(theme.code)
            .map(|((k, _), c)| (k.to_string(), hex(c)))
            .collect(),
        terminal: theme.terminal.iter().map(|c| hex(*c)).collect(),
        toolbar: (theme.toolbar != theme.ui).then(|| Part {
            base: base(&theme.toolbar),
            colors: names(&theme.toolbar),
        }),
        icons: String::new(),
    }
}

pub fn hex(c: Color32) -> String {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    themes::hex([r, g, b, a])
}

pub fn parse(s: &str) -> Option<Color32> {
    themes::parse_hex(s).map(|[r, g, b, a]| Color32::from_rgba_unmultiplied(r, g, b, a))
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

/// The colour of a kind of code, in the editor's colours.
pub fn token(t: Token) -> Color32 {
    current().code[kind(t)]
}

/// The 256 colours of a terminal: the theme's sixteen, then the fixed ones.
pub fn terminal(i: u8) -> Color32 {
    match i {
        0..=15 => current().terminal[i as usize],
        16..=231 => {
            let n = i - 16;
            let v = |n: u8| if n == 0 { 0 } else { 55 + n * 40 };
            Color32::from_rgb(v(n / 36), v(n / 6 % 6), v(n % 6))
        }
        _ => Color32::from_gray(8 + (i - 232) * 10),
    }
}

// ---- fonts ------------------------------------------------------------------

/// The interface's text size the user chose, against the normal 13.
static UI_SCALE: AtomicU32 = AtomicU32::new(0x3f80_0000);

fn scaled(size: f32) -> f32 {
    (size * f32::from_bits(UI_SCALE.load(Ordering::Relaxed))).round()
}

/// The size of the interface's text (13 is normal); code has its own.
pub fn set_ui_size(ctx: &egui::Context, size: f32) {
    let k = (size / 13.0).clamp(0.75, 1.6);
    if UI_SCALE.swap(k.to_bits(), Ordering::Relaxed) != k.to_bits() {
        let p = current().ui;
        ctx.all_styles_mut(|s| style(s, &p));
    }
}

pub fn ui(size: f32) -> FontId {
    FontId::new(scaled(size), FontFamily::Proportional)
}

pub fn medium(size: f32) -> FontId {
    FontId::new(scaled(size), FontFamily::Name("medium".into()))
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(scaled(size), FontFamily::Name("semibold".into()))
}

pub fn light(size: f32) -> FontId {
    FontId::new(scaled(size), FontFamily::Name("light".into()))
}

/// The brand's face (Albert Sans Light), only where the brand speaks: the splash
/// screen and the setup. The interface itself is Inter.
pub fn brand(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("brand".into()))
}

pub fn mono(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}

fn fonts(chosen: &crate::fonts::Chosen) -> FontDefinitions {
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
    // The user's fonts come first; the bundled ones stay behind them for what they
    // lack, and what the interface font lacks (arrows, Greek, Cyrillic) comes from the
    // code font.
    let mut first = |family: &str, own: Option<&Arc<FontData>>| -> Vec<String> {
        let name = format!("user {family}");
        match own {
            Some(d) => {
                f.font_data.insert(name.clone(), d.clone());
                vec![name]
            }
            None => Vec::new(),
        }
    };
    let ui = chosen.ui.as_ref();
    let lists = [
        (FontFamily::Proportional, "regular", first("regular", ui.map(|u| &u[0]))),
        (
            FontFamily::Name("medium".into()),
            "medium",
            first("medium", ui.map(|u| &u[1])),
        ),
        (
            FontFamily::Name("semibold".into()),
            "semibold",
            first("semibold", ui.map(|u| &u[2])),
        ),
        (
            FontFamily::Name("light".into()),
            "light",
            first("light", ui.map(|u| &u[3])),
        ),
        (FontFamily::Name("brand".into()), "brand", Vec::new()),
    ];
    // The fallback only fills in letters: the bundled code font stays ahead of it
    // when no code font was chosen.
    let mut code = first("code", chosen.editor.as_ref());
    if code.is_empty() {
        code.push("mono".to_string());
    }
    code.extend(first("fallback", chosen.fallback.as_ref()));
    for (family, name, mut list) in lists {
        list.extend([name.to_string(), "mono".to_string()]);
        f.families.insert(family, list);
    }
    let mut list = code;
    // Behind the chosen ones: the bundled code font, then the interface font.
    list.extend(["mono".to_string(), "regular".to_string()]);
    f.families.insert(FontFamily::Monospace, list);
    f
}

/// Puts fonts in use: the bundled ones, behind any the user chose (already checked).
pub fn set_fonts(ctx: &egui::Context, chosen: &crate::fonts::Chosen) {
    ctx.set_fonts(fonts(chosen));
}

/// Code into a layout. Without ligatures every sign of a run of signs is a piece of
/// its own: a font joins signs (`=>`, `!=`, `===`) only within one piece, and
/// `LayoutJob::append` would join pieces of the same look.
pub fn append_code(job: &mut egui::text::LayoutJob, text: &str, format: egui::TextFormat, ligatures: bool) {
    if ligatures || !text.bytes().any(|b| b.is_ascii_punctuation()) {
        job.append(text, 0.0, format);
        return;
    }
    let push = |job: &mut egui::text::LayoutJob, piece: &str| {
        let at = job.text.len();
        job.text.push_str(piece);
        let range = egui::text::ByteIndex(at)..egui::text::ByteIndex(job.text.len());
        job.sections.push(egui::text::LayoutSection::new(range, format.clone()));
    };
    let mut start = 0;
    let mut was_sign = false;
    for (i, c) in text.char_indices() {
        let sign = c.is_ascii_punctuation();
        if sign && was_sign {
            push(job, &text[start..i]);
            start = i;
        }
        was_sign = sign;
    }
    push(job, &text[start..]);
}

/// Called once, before the first frame: the product's colour and the fonts.
pub fn install(ctx: &egui::Context, accent: Color32) {
    PRODUCT.store(
        u32::from_be_bytes([0, accent.r(), accent.g(), accent.b()]),
        Ordering::Relaxed,
    );
    ctx.set_fonts(fonts(&crate::fonts::Chosen::default()));
    set(ctx, built_in("dark", None));
}

/// Puts a theme in use, for every part of the window.
pub fn set(ctx: &egui::Context, theme: Theme) {
    if current() == &theme {
        return;
    }
    let dark = theme.ui.dark;
    // A theme is small and changes seldom: kept for the rest of the run, so that a
    // palette can be lent out for as long as anybody wants.
    let theme: &'static Theme = Box::leak(Box::new(theme));
    *CURRENT.write().unwrap_or_else(std::sync::PoisonError::into_inner) = theme;
    GENERATION.fetch_add(1, Ordering::Relaxed);
    ctx.set_theme(if dark { egui::Theme::Dark } else { egui::Theme::Light });
    ctx.all_styles_mut(|s| style(s, &theme.ui));
}

/// The built-in Dark or Light in the product's colour; Setup and tests use it.
pub fn set_dark(ctx: &egui::Context, dark: bool) {
    set(ctx, built_in(if dark { "dark" } else { "light" }, None));
}

fn style(s: &mut egui::Style, p: &Palette) {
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
}

/// Tests that put a theme in use take turns: there is one for the whole program.
#[cfg(test)]
pub(crate) static TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    fn every_built_in(accent: Color32) -> Vec<Theme> {
        BUILT_IN
            .iter()
            .map(|(id, text)| {
                let file = ThemeFile::parse(text).unwrap_or_else(|e| panic!("{id}: {e}"));
                let (t, problems) = build(id, &file, Some(accent));
                assert!(problems.is_empty(), "{id}: {problems:?}");
                t
            })
            .collect()
    }

    #[test]
    fn everything_is_readable_in_every_theme_and_product_colour() {
        for accent in [0x5b7bff, 0xe08a55, 0x3f5fbf, 0xc4f042, 0xf5d76e, 0x2ba84a, 0xff4f8b] {
            for t in every_built_in(rgb(accent)) {
                // High Contrast keeps its promise: 7 to 1 for text.
                let text = if t.id == "high-contrast" { 7.0 } else { 4.5 };
                for (part, p) in [("ui", t.ui), ("toolbar", t.toolbar)] {
                    let name = format!("{} {part} {accent:x}", t.id);
                    for ground in [p.panel, p.editor, p.popup, p.selected] {
                        assert!(contrast(p.text, ground) >= text, "text {name}");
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
    }

    #[test]
    fn code_is_readable_in_every_theme() {
        for t in every_built_in(product()) {
            for (name, k) in KINDS {
                if matches!(k, Token::Strong | Token::Emphasis | Token::Heading | Token::Link) {
                    continue;
                }
                let want = if t.id == "high-contrast" { 7.0 } else { 4.4 };
                assert!(contrast(t.code[kind(k)], t.editor.editor) >= want, "{name} in {}", t.id);
            }
        }
    }

    #[test]
    fn a_theme_written_out_reads_back_the_same() {
        for t in every_built_in(rgb(0xe08a55)) {
            let text = export(&t).to_text();
            let file = ThemeFile::parse(&text).expect("reads");
            // Without an accent of its own: every colour is written, nothing comes from it.
            let (again, problems) = build(&t.id, &file, Some(rgb(0x00ff00)));
            assert!(problems.is_empty(), "{problems:?}");
            assert_eq!(again, t, "{}", t.id);
        }
    }

    #[test]
    fn a_bad_theme_file_is_told_and_the_rest_is_kept() {
        let file = ThemeFile::parse(
            "name = \"X\"\nbase = \"light\"\n[colors]\npanel = \"#123456\"\ntext = \"blue\"\nnope = \"#fff\"\n[code]\nkeyword = \"#ff0000\"\nnothing = \"#fff\"\n",
        )
        .expect("reads");
        let (t, problems) = build("x", &file, None);
        assert_eq!(t.ui.panel, rgb(0x123456));
        assert_eq!(t.ui.text, base(false).text);
        assert_eq!(t.code[kind(Token::Keyword)], rgb(0xff0000));
        assert_eq!(problems.len(), 3, "{problems:?}");
    }

    #[test]
    fn signs_stay_apart_without_ligatures() {
        let f = egui::TextFormat::default();
        let mut job = egui::text::LayoutJob::default();
        append_code(&mut job, "a => b !== c", f.clone(), false);
        let pieces: Vec<&str> = job
            .sections
            .iter()
            .map(|s| &job.text[s.byte_range.start.0..s.byte_range.end.0])
            .collect();
        assert_eq!(pieces, ["a =", "> b !", "=", "= c"]);
        let mut job = egui::text::LayoutJob::default();
        append_code(&mut job, "a => b", f, true);
        assert_eq!(job.sections.len(), 1);
    }

    #[test]
    fn each_part_draws_in_its_own_colours() {
        let _one = TESTS.lock();
        let mut t = built_in("light-dark-toolbar", None);
        with_scheme(&mut t, &built_in("dark", None));
        let ctx = egui::Context::default();
        set(&ctx, t);
        assert!(!p().dark);
        {
            let _bar = on(Surface::Toolbar);
            assert!(p().dark);
            {
                let _menu = on(Surface::Ui);
                assert!(!p().dark);
            }
            assert!(p().dark);
        }
        let _code = on(Surface::Editor);
        assert!(p().dark);
        assert_eq!(token(Token::Keyword), built_in("dark", None).code[kind(Token::Keyword)]);
    }
}
