//! What a plugin can add to the windows, on top of the platform's own list.

use std::path::Path;
use std::rc::Rc;

use daedalus_platform::ext::Registry;
use egui::Ui;

use crate::ide::Ide;

/// A plugin is part of the program. It adds to the platform; the platform
/// never names it.
pub trait Plugin {
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;
    fn description(&self) -> &'static str;
    fn register(&self, to: &mut Extensions);
    /// Its own version; `None` for a plugin that is part of the program, which has
    /// the program's.
    fn version(&self) -> Option<&str> {
        None
    }
    fn author(&self) -> &str {
        ""
    }
    /// Where an installed plugin is; `None` for one that is part of the program.
    fn folder(&self) -> Option<&Path> {
        None
    }
    /// Its logo, an SVG. Without one, an installed plugin's `logo.svg` is shown, or the
    /// first letters of its name.
    fn logo(&self) -> Option<&'static [u8]> {
        None
    }
    /// Whose work it carries, for About: "Uses X by Y (licence)". Empty: nothing to say.
    fn credits(&self) -> &'static str {
        ""
    }
    /// What kind of plugin it is: the Plugins window lists them by kind.
    fn category(&self) -> &'static str {
        "Other Tools"
    }
}

#[derive(Default)]
pub struct Extensions {
    pub core: Registry,
    pub windows: Vec<Box<dyn ToolWindow>>,
    pub actions: Vec<Action>,
    pub corners: Vec<Corner>,
    pub settings: Vec<SettingsPage>,
    pub completers: Vec<Completer>,
    pub previews: Vec<Preview>,
    /// Run at every frame, before anything is drawn.
    pub ticks: Vec<fn(&mut Ide)>,
    pub editor_hooks: Vec<EditorHook>,
    pub colors: Vec<ColorFinder>,
    /// The picture a place of a file names (`src="logo.png"`), shown when the mouse
    /// rests on it.
    pub pictures: Vec<PictureFinder>,
}

/// The picture file a place of a file names, if it names one.
pub type PictureFinder = fn(&Ide, &crate::editor::Editor, usize) -> Option<std::path::PathBuf>;

/// The colours in one line of a language (by its id): where (in bytes), and which.
pub type ColorsInLine = fn(language: &str, line: &str) -> Vec<(std::ops::Range<usize>, egui::Color32)>;

/// Colours written in code: a swatch beside the line, which opens a picker.
#[derive(Clone, Copy)]
pub struct ColorFinder {
    /// The colours in one line of a language (by its id): where, and which.
    pub find: ColorsInLine,
    /// A colour written as `was` was written (#hex stays #hex).
    pub write: fn(was: &str, color: egui::Color32) -> String,
}

/// A plugin's part in the editor that has the keyboard.
#[derive(Clone, Copy)]
pub struct EditorHook {
    /// Before the editor reads the keys: what it takes is not typed.
    pub keys: fn(&mut Ui, &mut crate::editor::Editor, &mut Ide),
    /// Drawn after the editor, at the caret (its top left, and the row's height).
    pub overlay: fn(&Ui, &crate::editor::Editor, &mut Ide, egui::Pos2, f32),
}

/// Completions a plugin knows by itself, for the word that begins at `start`.
pub type Completer = fn(&Ide, &crate::editor::Editor, start: usize) -> Vec<daedalus_platform::lsp::Completion>;

/// Shows a file as it will look, in the Preview window.
#[derive(Clone, Copy)]
pub struct Preview {
    pub languages: &'static [&'static str],
    pub ui: fn(&mut Ui, &mut Ide, text: &str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Bottom,
}

/// A window at the side or at the bottom, with a button in the stripe.
pub trait ToolWindow {
    fn id(&self) -> &'static str;
    fn title(&self) -> &'static str;
    fn icon(&self) -> &'static str;
    fn side(&self) -> Side;
    /// Such as "Alt+1".
    fn keys(&self) -> &'static str {
        ""
    }
    /// Without a button when `false`.
    fn available(&self, _ide: &Ide) -> bool {
        true
    }
    /// A dot on its button.
    fn alert(&self, _ide: &Ide) -> bool {
        false
    }
    /// Buttons at the right of its title.
    fn header(&mut self, _ui: &mut Ui, _ide: &mut Ide) {}
    /// Tabs beside its title.
    fn tabs(&mut self, _ui: &mut Ui, _ide: &mut Ide) {}
    fn ui(&mut self, ui: &mut Ui, ide: &mut Ide);
}

/// Something the user can do: in a menu, by a shortcut, or by its name.
#[derive(Clone)]
pub struct Action {
    pub id: String,
    pub name: String,
    pub icon: &'static str,
    /// "Edit" or "Edit/Lines"; empty is only found by name. A name that
    /// starts with "-" begins a new group.
    pub menu: &'static str,
    /// Shortcuts, separated by a space.
    pub keys: &'static str,
    /// Only while the caret is in the editor.
    pub in_editor: bool,
    pub enabled: fn(&Ide) -> bool,
    pub run: Rc<dyn Fn(&mut Ide)>,
}

impl Action {
    pub fn new(id: &str, name: &str, menu: &'static str, keys: &'static str, run: impl Fn(&mut Ide) + 'static) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            icon: "",
            menu,
            keys,
            in_editor: false,
            enabled: |_| true,
            run: Rc::new(run),
        }
    }

    pub fn icon(mut self, icon: &'static str) -> Self {
        self.icon = icon;
        self
    }

    pub fn when(mut self, enabled: fn(&Ide) -> bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn editor(mut self) -> Self {
        self.in_editor = true;
        self.enabled = |i| i.editor().is_some();
        self
    }
}

/// Buttons that appear in the top right corner of an editor when the mouse
/// is near.
#[derive(Clone, Copy)]
pub struct Corner {
    pub shows: fn(&Ide, &Path) -> bool,
    pub width: fn(&Ide) -> f32,
    pub ui: fn(&mut Ui, &mut Ide, &Path),
}

#[derive(Clone, Copy)]
pub struct SettingsPage {
    /// The group it is listed under, such as "Languages & Frameworks"; empty is on its own.
    pub group: &'static str,
    pub name: &'static str,
    /// Words the search over the pages finds it by, besides its name.
    pub words: &'static str,
    pub ui: fn(&mut Ui, &mut Ide),
}

/// One dialog or popup over the window.
pub trait Dialog {
    /// `false` closes it.
    fn show(&mut self, ui: &mut Ui, ide: &mut Ide) -> bool;
}

/// What makes an IDE out of the platform.
pub struct Product {
    /// "Daedalus Web"
    pub name: &'static str,
    /// Its own folder for settings: "Web1.0".
    pub folder: &'static str,
    pub version: &'static str,
    /// Its releases on GitHub, "owner/repository", for Check for Updates; empty when
    /// it is not published.
    pub releases: &'static str,
    /// What it is for, in one sentence.
    pub about: &'static str,
    pub accent: egui::Color32,
    /// Its tile, and the cut for 32 px and smaller.
    pub tile: &'static [u8],
    pub tile_small: &'static [u8],
    /// The window's icon, a PNG-free RGBA drawing of the tile is made from it.
    pub plugins: Vec<Box<dyn Plugin>>,
}
