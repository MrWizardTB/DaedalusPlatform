//! Themes as files: colours by name in TOML. The windows turn the names into
//! colours; here they are only read, listed and written.
//!
//! ```toml
//! name = "Night Blue"
//! base = "dark"            # what is not given comes from Dark (or Light)
//! accent = "#5b7bff"       # optional
//! [colors]                 # the colours of the interface, by name
//! panel = "#1d2230"
//! [code]                   # the colours of code, by kind
//! keyword = "#c792ea"
//! [toolbar]                # optional: the toolbar in other colours
//! base = "dark"
//! ```

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The colours of one part of the window.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Part {
    pub base: String,
    pub colors: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeFile {
    pub name: String,
    /// "dark" or "light".
    pub base: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub accent: String,
    pub colors: BTreeMap<String, String>,
    pub code: BTreeMap<String, String>,
    /// The sixteen colours of a terminal, black to bright white.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub terminal: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub toolbar: Option<Part>,
    /// An icon pack that comes with the theme: a folder in the icons folder.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub icons: String,
}

impl ThemeFile {
    pub fn parse(text: &str) -> Result<Self, String> {
        let t: Self = toml::from_str(text).map_err(|e| e.message().to_string())?;
        if t.name.trim().is_empty() {
            return Err("It has no name (name = \"…\").".into());
        }
        if !matches!(t.base.as_str(), "dark" | "light") {
            return Err(format!("base is \"{}\"; it can be \"dark\" or \"light\".", t.base));
        }
        Ok(t)
    }

    pub fn to_text(&self) -> String {
        toml::to_string_pretty(self).unwrap_or_default()
    }
}

/// A theme file of the user's themes folder.
#[derive(Clone, Debug)]
pub struct Found {
    /// The file's name without `.toml`.
    pub id: String,
    pub path: PathBuf,
    pub file: Result<ThemeFile, String>,
}

/// Every `.toml` in `dir`, by name. A file that cannot be read is listed with why.
pub fn in_folder(dir: &Path) -> Vec<Found> {
    let mut all: Vec<Found> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "toml"))
        .filter_map(|path| {
            let id = path.file_stem()?.to_str()?.to_string();
            let file = std::fs::read_to_string(&path)
                .map_err(|e| e.to_string())
                .and_then(|t| ThemeFile::parse(&t));
            Some(Found { id, path, file })
        })
        .collect();
    all.sort_by(|a, b| a.id.cmp(&b.id));
    all
}

/// Folders in `dir` (icon packs, font folders), by name.
pub fn folders(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut all: Vec<(String, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .filter_map(|p| Some((p.file_name()?.to_str()?.to_string(), p)))
        .collect();
    all.sort();
    all
}

/// `#rgb`, `#rrggbb` or `#rrggbbaa`, as red, green, blue and alpha.
pub fn parse_hex(s: &str) -> Option<[u8; 4]> {
    let h = s.trim().strip_prefix('#')?;
    if !h.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let v = |i: usize, n: usize| u8::from_str_radix(h.get(i..i + n)?, 16).ok();
    match h.len() {
        3 => Some([v(0, 1)? * 17, v(1, 1)? * 17, v(2, 1)? * 17, 255]),
        6 => Some([v(0, 2)?, v(2, 2)?, v(4, 2)?, 255]),
        8 => Some([v(0, 2)?, v(2, 2)?, v(4, 2)?, v(6, 2)?]),
        _ => None,
    }
}

pub fn hex([r, g, b, a]: [u8; 4]) -> String {
    if a == 255 {
        format!("#{r:02x}{g:02x}{b:02x}")
    } else {
        format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
    }
}

/// A name for a file made from a theme's name: lower case, words joined by `-`.
pub fn file_name(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let s = s.split('-').filter(|w| !w.is_empty()).collect::<Vec<_>>().join("-");
    if s.is_empty() { "theme".into() } else { s }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_are_read_and_written() {
        assert_eq!(parse_hex("#fff"), Some([255, 255, 255, 255]));
        assert_eq!(parse_hex("#5b7bff"), Some([0x5b, 0x7b, 0xff, 255]));
        assert_eq!(parse_hex("#00000080"), Some([0, 0, 0, 0x80]));
        assert_eq!(parse_hex("5b7bff"), None);
        assert_eq!(parse_hex("#5b7bfg"), None);
        assert_eq!(hex([0x5b, 0x7b, 0xff, 255]), "#5b7bff");
        assert_eq!(file_name("Night Blue!"), "night-blue");
    }

    #[test]
    fn a_theme_file_needs_a_name_and_a_base() {
        let t = ThemeFile::parse("name = \"A\"\nbase = \"light\"\n[colors]\npanel = \"#fff\"\n").expect("read");
        assert_eq!(t.colors["panel"], "#fff");
        assert_eq!(ThemeFile::parse(&t.to_text()).expect("again"), t);
        assert!(ThemeFile::parse("base = \"dark\"").is_err());
        assert!(ThemeFile::parse("name = \"A\"\nbase = \"blue\"").is_err());
        assert!(ThemeFile::parse("name = [").is_err());
    }

    #[test]
    fn a_folder_lists_good_and_broken_files() {
        let d = crate::project::test_dir("themes");
        std::fs::write(d.join("a.toml"), "name = \"A\"\nbase = \"dark\"").expect("w");
        std::fs::write(d.join("b.toml"), "name = ").expect("w");
        std::fs::write(d.join("c.txt"), "").expect("w");
        let all = in_folder(&d);
        assert_eq!(all.len(), 2);
        assert!(all[0].file.is_ok());
        assert!(all[1].file.is_err());
    }
}
