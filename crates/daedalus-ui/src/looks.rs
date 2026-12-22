//! The themes to choose from: built-in, from plugins, and files of the themes
//! folder. Read when the IDE starts and when the user asks to read them again.

use std::path::{Path, PathBuf};

use daedalus_platform::ext::Registry;
use daedalus_platform::settings::SYSTEM_THEME;
use daedalus_platform::themes::{self, ThemeFile};

use crate::theme::{self, Theme};

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    BuiltIn,
    Plugin,
    File(PathBuf),
}

#[derive(Clone, Debug)]
pub struct Choice {
    pub id: String,
    pub name: String,
    pub source: Source,
    /// Why it cannot be used, for a file that cannot be read.
    pub file: Result<ThemeFile, String>,
}

impl Choice {
    pub fn dark(&self) -> bool {
        self.file.as_ref().is_ok_and(|f| f.base != "light")
    }
}

#[derive(Default)]
pub struct Looks {
    pub themes: Vec<Choice>,
    /// What was last told about mistakes in the themes, so it is told once.
    pub told: Vec<String>,
    /// Every font family, once they have been looked for.
    pub families: Option<std::sync::Arc<Vec<crate::fonts::Family>>>,
    /// The fonts looked for now.
    pub looking: bool,
    /// The editor's and the interface's font in use, as chosen.
    pub fonts_now: (String, String, String),
    pub fonts_told: Vec<String>,
    /// The icon pack in use: "" for the built-in icons.
    pub pack_now: String,
}

/// The folder of the user's icon packs: a folder of SVGs each.
pub fn icons_dir(config: &Path) -> PathBuf {
    config.join("icons")
}

/// The icon packs to choose from: id and name, the built-in icons first.
pub fn packs(registry: &Registry, config: &Path) -> Vec<(String, String)> {
    let mut all = vec![(String::new(), "Built-in".to_string())];
    all.extend(
        registry
            .icon_packs
            .iter()
            .map(|p| (p.id.to_string(), p.name.to_string())),
    );
    all.extend(
        themes::folders(&icons_dir(config))
            .into_iter()
            .map(|(name, _)| (format!("folder:{name}"), name)),
    );
    all
}

/// The icons of a pack, by name. Those of a folder are read once and kept.
pub fn pack_icons(id: &str, registry: &Registry, config: &Path) -> Result<Vec<(String, &'static [u8])>, String> {
    if id.is_empty() {
        return Ok(Vec::new());
    }
    if let Some(p) = registry.icon_packs.iter().find(|p| p.id == id) {
        return Ok(p.icons.iter().map(|(n, b)| (n.to_string(), *b)).collect());
    }
    let name = id.strip_prefix("folder:").unwrap_or(id);
    let dir = icons_dir(config).join(name);
    let files = std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut out = Vec::new();
    for path in files.flatten().map(|e| e.path()) {
        if path.extension().is_some_and(|e| e == "svg")
            && let (Some(stem), Ok(bytes)) = (path.file_stem().and_then(|s| s.to_str()), std::fs::read(&path))
        {
            // Kept for the rest of the run: an icon is drawn from these bytes in every frame.
            out.push((stem.to_string(), &*Box::leak(bytes.into_boxed_slice())));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

/// "system" as Dark or Light.
fn resolve(id: &str, system_dark: bool) -> &str {
    match id {
        SYSTEM_THEME if system_dark => "dark",
        SYSTEM_THEME => "light",
        _ => id,
    }
}

/// The folder of the user's theme files.
pub fn themes_dir(config: &Path) -> PathBuf {
    config.join("themes")
}

impl Looks {
    pub fn new(registry: &Registry, config: &Path) -> Self {
        let mut l = Self::default();
        l.read(registry, config);
        l
    }

    pub fn read(&mut self, registry: &Registry, config: &Path) {
        let parse = |text: &str| ThemeFile::parse(text);
        let mut all: Vec<Choice> = theme::BUILT_IN
            .iter()
            .map(|(id, text)| (id, parse(text), Source::BuiltIn))
            .chain(
                registry
                    .themes
                    .iter()
                    .map(|(id, text)| (id, parse(text), Source::Plugin)),
            )
            .map(|(id, file, source)| Choice {
                id: id.to_string(),
                name: file.as_ref().map_or_else(|_| id.to_string(), |f| f.name.clone()),
                source,
                file,
            })
            .collect();
        for f in themes::in_folder(&themes_dir(config)) {
            all.push(Choice {
                id: format!("file:{}", f.id),
                name: f.file.as_ref().map_or_else(|_| f.id.clone(), |t| t.name.clone()),
                source: Source::File(f.path),
                file: f.file,
            });
        }
        self.themes = all;
    }

    pub fn get(&self, id: &str) -> Option<&Choice> {
        self.themes.iter().find(|c| c.id == id)
    }

    /// The theme to use for a setting, and what was wrong on the way.
    pub fn make(
        &self,
        theme_id: &str,
        scheme: &str,
        accent: &str,
        code: &std::collections::BTreeMap<String, String>,
        system_dark: bool,
    ) -> (Theme, Vec<String>) {
        let mut problems = Vec::new();
        let accent = if accent.is_empty() {
            None
        } else {
            let c = theme::parse(accent);
            if c.is_none() {
                problems.push(format!("The accent colour \"{accent}\" is not a colour (#rrggbb)."));
            }
            c
        };
        let resolve = |id: &str| resolve(id, system_dark).to_string();
        let one = |id: &str, problems: &mut Vec<String>| -> Option<Theme> {
            let id = &resolve(id);
            match self.get(id).map(|c| (c, &c.file)) {
                Some((c, Ok(file))) => {
                    let (t, mistakes) = theme::build(id, file, accent);
                    problems.extend(mistakes.into_iter().map(|m| format!("{}: {m}", c.name)));
                    Some(t)
                }
                Some((c, Err(e))) => {
                    problems.push(format!("{} cannot be used: {e}", c.name));
                    None
                }
                None => {
                    problems.push(format!("There is no theme \"{id}\"."));
                    None
                }
            }
        };
        let mut t = one(theme_id, &mut problems).unwrap_or_else(|| theme::built_in("dark", accent));
        if !scheme.is_empty()
            && resolve(scheme) != t.id
            && let Some(s) = one(scheme, &mut problems)
        {
            theme::with_scheme(&mut t, &s);
        }
        theme::recolor_code(&mut t.code, code, &mut problems);
        (t, problems)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn files_of_the_themes_folder_are_themes_and_broken_ones_are_told() {
        let config = daedalus_platform::project::test_dir("looks");
        let dir = themes_dir(&config);
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::write(
            dir.join("sea.toml"),
            "name = \"Sea\"\nbase = \"dark\"\n[colors]\npanel = \"#102030\"\n",
        )
        .expect("w");
        std::fs::write(dir.join("bad.toml"), "name = ").expect("w");
        let l = Looks::new(&Registry::default(), &config);
        assert!(l.get("dark").is_some() && l.get("high-contrast").is_some());
        let none = BTreeMap::new();
        let (t, problems) = l.make("file:sea", "", "", &none, true);
        assert_eq!(theme::hex(t.ui.panel), "#102030");
        assert!(problems.is_empty(), "{problems:?}");
        let (t, problems) = l.make("file:bad", "", "", &none, true);
        assert_eq!(t.id, "dark");
        assert_eq!(problems.len(), 1, "{problems:?}");
        let (t, problems) = l.make("gone", "", "#12", &none, true);
        assert_eq!((t.id.as_str(), problems.len()), ("dark", 2));
        // Like the system: Light when the system is light.
        assert_eq!(l.make(SYSTEM_THEME, "", "", &none, false).0.id, "light");
        // A light window with dark code.
        let (t, _) = l.make("light", "dark", "", &none, true);
        assert!(!t.ui.dark && t.editor.dark);
    }
}
