//! Fonts besides the bundled ones: those installed on the computer, and files put
//! in the fonts folder. A font is read and checked before egui gets it, since egui
//! stops the program on a font it cannot read.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use fontique::{Blob, Collection, CollectionOptions, FontInfo, FontStyle, SourceKind};
use skrifa::instance::{LocationRef, Size};
use skrifa::{FontRef, MetadataProvider};

/// One face of a family: a file, and the font in it.
#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    pub path: PathBuf,
    pub index: u32,
    pub weight: f32,
    pub italic: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Family {
    pub name: String,
    /// Every letter as wide as the next: right for code.
    pub mono: bool,
    /// From the fonts folder, not installed.
    pub own: bool,
    pub faces: Vec<Face>,
}

/// The folder of fonts used without installing them.
pub fn fonts_dir(config: &Path) -> PathBuf {
    config.join("fonts")
}

/// Every family there is, by name: the fonts folder's and the computer's.
/// The families of the fonts folder and of the computer, and the files of the fonts
/// folder that could not be read.
pub fn scan(config: &Path) -> (Vec<Family>, Vec<String>) {
    let mut c = Collection::new(CollectionOptions {
        shared: false,
        system_fonts: true,
    });
    let mut all: BTreeMap<String, Family> = BTreeMap::new();
    // The fonts folder first: its files win over installed ones of the same name.
    let dir = fonts_dir(config);
    let mut broken = Vec::new();
    for path in files(&dir) {
        let name = || path.strip_prefix(&dir).unwrap_or(&path).display().to_string();
        let Ok(data) = std::fs::read(&path) else {
            broken.push(name());
            continue;
        };
        let found = c.register_fonts(Blob::from(data), None);
        if found.is_empty() {
            broken.push(name());
        }
        for (id, fonts) in found {
            let Some(name) = c.family_name(id).map(str::to_string) else {
                continue;
            };
            let mono = mono_of(&fonts);
            let faces = fonts.iter().map(|f| face(f, &path)).collect();
            add(&mut all, name, faces, mono, true);
        }
    }
    let names: Vec<String> = c.family_names().map(str::to_string).collect();
    for name in names {
        if all.contains_key(&name) {
            continue;
        }
        let Some(family) = c.family_by_name(&name) else {
            continue;
        };
        let fonts: Vec<FontInfo> = family
            .fonts()
            .iter()
            .filter(|f| matches!(f.source().kind, SourceKind::Path(_)))
            .cloned()
            .collect();
        let faces: Vec<Face> = fonts
            .iter()
            .filter_map(|f| match &f.source().kind {
                SourceKind::Path(p) => Some(face(f, p)),
                SourceKind::Memory(_) => None,
            })
            .collect();
        if !faces.is_empty() {
            add(&mut all, name, faces, mono_of(&fonts), false);
        }
    }
    (all.into_values().collect(), broken)
}

fn add(all: &mut BTreeMap<String, Family>, name: String, faces: Vec<Face>, mono: bool, own: bool) {
    let family = Family {
        mono,
        own,
        faces,
        name: name.clone(),
    };
    all.insert(name, family);
}

/// Is the family's regular face a code font? Its file is mapped, not read whole.
fn mono_of(fonts: &[FontInfo]) -> bool {
    let by = |f: &&FontInfo| {
        let w = f.weight().value();
        (
            !matches!(f.style(), FontStyle::Normal),
            ((w - 400.0).abs() * 10.0) as i64,
        )
    };
    fonts
        .iter()
        .min_by_key(by)
        .and_then(|f| Some((f.load(None)?, f.index())))
        .is_some_and(|(blob, i)| is_mono(blob.as_ref(), i))
}

fn face(f: &FontInfo, path: &Path) -> Face {
    Face {
        path: path.to_path_buf(),
        index: f.index(),
        weight: f.weight().value(),
        italic: !matches!(f.style(), FontStyle::Normal),
    }
}

/// Font files in a folder and the folders in it.
fn files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                dirs.push(p);
            } else if p
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "ttf" | "otf" | "ttc" | "otc"))
            {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

/// Are `i`, `W` and `0` as wide as each other?
fn is_mono(data: &[u8], index: u32) -> bool {
    let Ok(f) = FontRef::from_index(data, index) else {
        return false;
    };
    let map = f.charmap();
    let m = f.glyph_metrics(Size::unscaled(), LocationRef::default());
    let w = |c: char| map.map(c).and_then(|g| m.advance_width(g));
    match (w('i'), w('W'), w('0')) {
        (Some(a), Some(b), Some(c)) => a > 0.0 && (a - b).abs() < 0.5 && (a - c).abs() < 0.5,
        _ => false,
    }
}

/// The upright face nearest to a weight (400 is regular), or any if there is none.
pub fn nearest(family: &Family, weight: f32) -> Option<&Face> {
    let by = |f: &&Face| (f.italic, ((f.weight - weight).abs() * 10.0) as i64);
    family.faces.iter().min_by_key(by)
}

/// A font checked the way egui reads fonts: by the shaper, then by the outlines.
pub fn check(data: &[u8], index: u32) -> Result<(), String> {
    skrifa::raw::model::Font::new(data.to_vec(), index).ok_or("It is not a font that can be read.")?;
    let f = FontRef::from_index(data, index).map_err(|e| format!("It cannot be read: {e}"))?;
    let Some(a) = f.charmap().map('a') else {
        return Err("It has no letters.".into());
    };
    if f.outline_glyphs().get(a).is_none() {
        return Err("It has no outlines.".into());
    }
    Ok(())
}

/// A face's file, checked, for egui.
pub fn read(face: &Face) -> Result<egui::FontData, String> {
    let data = std::fs::read(&face.path).map_err(|e| format!("{}: {e}", face.path.display()))?;
    check(&data, face.index)?;
    let mut font = egui::FontData::from_owned(data);
    font.index = face.index;
    Ok(font)
}

/// The fonts in use besides the bundled ones, read and checked.
#[derive(Clone, Default)]
pub struct Chosen {
    pub editor: Option<Arc<egui::FontData>>,
    /// For the letters the editor's font lacks.
    pub fallback: Option<Arc<egui::FontData>>,
    /// Regular, medium, semibold and light.
    pub ui: Option<[Arc<egui::FontData>; 4]>,
}

/// Reads the chosen families. What cannot be used is told, and the bundled font is used.
pub fn choose(families: &[Family], editor: &str, fallback: &str, ui: &str) -> (Chosen, Vec<String>) {
    let mut problems = Vec::new();
    let mut find = |name: &str| -> Option<&Family> {
        if name.is_empty() {
            return None;
        }
        let f = families.iter().find(|f| f.name == name);
        if f.is_none() {
            problems.push(format!("The font \"{name}\" is not on this computer."));
        }
        f
    };
    let editor_family = find(editor).cloned();
    let fallback_family = find(fallback).cloned();
    let ui_family = find(ui).cloned();
    let mut load = |family: &Family, weight: f32| -> Option<Arc<egui::FontData>> {
        let face = nearest(family, weight)?;
        match read(face) {
            Ok(d) => Some(Arc::new(d)),
            Err(e) => {
                problems.push(format!("{}: {e}", family.name));
                None
            }
        }
    };
    let editor = editor_family.and_then(|f| load(&f, 400.0));
    let fallback = fallback_family.and_then(|f| load(&f, 400.0));
    let ui = ui_family.and_then(|f| {
        let regular = load(&f, 400.0)?;
        let mut weight = |w: f32| load(&f, w).unwrap_or_else(|| regular.clone());
        Some([regular.clone(), weight(500.0), weight(600.0), weight(300.0)])
    });
    (Chosen { editor, fallback, ui }, problems)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MONO: &[u8] = include_bytes!("../../../assets/fonts/JetBrainsMono-Regular.ttf");
    const SANS: &[u8] = include_bytes!("../../../assets/fonts/Inter-Regular.ttf");

    #[test]
    fn a_font_is_checked_before_egui_gets_it() {
        assert!(check(MONO, 0).is_ok());
        assert!(check(&MONO[..MONO.len() / 3], 0).is_err());
        assert!(check(b"not a font at all", 0).is_err());
        assert!(check(MONO, 3).is_err());
    }

    #[test]
    fn code_fonts_are_told_from_others() {
        assert!(is_mono(MONO, 0));
        assert!(!is_mono(SANS, 0));
    }

    #[test]
    fn fonts_of_the_fonts_folder_are_found_and_a_broken_one_is_told() {
        let config = daedalus_platform::project::test_dir("fonts");
        let dir = fonts_dir(&config);
        std::fs::create_dir_all(dir.join("more")).expect("dir");
        std::fs::write(dir.join("more/Mono.ttf"), MONO).expect("w");
        std::fs::write(dir.join("Broken.ttf"), &MONO[..4000]).expect("w");
        let (all, broken) = scan(&config);
        assert_eq!(broken, ["Broken.ttf"], "a file that cannot be read is named");
        let jb = all.iter().find(|f| f.own && f.name == "JetBrains Mono").expect("found");
        assert!(jb.mono);
        let (chosen, problems) = choose(&all, "JetBrains Mono", "JetBrains Mono", "Nowhere Sans");
        assert!(chosen.editor.is_some() && chosen.fallback.is_some() && chosen.ui.is_none());
        assert_eq!(problems.len(), 1, "{problems:?}");
        // A file that breaks after it was found is told, not given to egui.
        let mut gone = jb.clone();
        gone.faces[0].path = dir.join("Broken.ttf");
        let (chosen, problems) = choose(&[gone], "JetBrains Mono", "", "");
        assert!(chosen.editor.is_none() && problems.len() == 1, "{problems:?}");
    }
}
