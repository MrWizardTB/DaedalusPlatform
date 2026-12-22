//! The IDE's windows, each its own program: which project each has open, so that a
//! project is never open twice, and how a new window starts.

use std::path::{Path, PathBuf};

fn folder(config: &Path) -> PathBuf {
    config.join("windows")
}

fn alive(pid: u32) -> bool {
    if cfg!(target_os = "linux") {
        Path::new(&format!("/proc/{pid}")).exists()
    } else {
        true
    }
}

/// Writes down that this program has `root` open (or none).
pub fn register(config: &Path, root: Option<&Path>) {
    let dir = folder(config);
    std::fs::create_dir_all(&dir).ok();
    let text = root.map(|r| r.to_string_lossy().into_owned()).unwrap_or_default();
    crate::project::write_file(&dir.join(std::process::id().to_string()), &text).ok();
}

/// This window is closing.
pub fn unregister(config: &Path) {
    std::fs::remove_file(folder(config).join(std::process::id().to_string())).ok();
}

/// The other windows that are open, and their projects; a window that ended without
/// saying so is forgotten.
pub fn others(config: &Path) -> Vec<(u32, Option<PathBuf>)> {
    let me = std::process::id();
    let mut out = Vec::new();
    for e in std::fs::read_dir(folder(config)).into_iter().flatten().flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else {
            continue;
        };
        if pid == me {
            continue;
        }
        if !alive(pid) {
            std::fs::remove_file(e.path()).ok();
            continue;
        }
        let text = std::fs::read_to_string(e.path()).unwrap_or_default();
        let root = (!text.trim().is_empty()).then(|| PathBuf::from(text.trim()));
        out.push((pid, root));
    }
    out
}

/// The window that has `root` open, if another one has.
pub fn window_with(config: &Path, root: &Path) -> Option<u32> {
    others(config)
        .into_iter()
        .find(|(_, r)| r.as_deref() == Some(root))
        .map(|(pid, _)| pid)
}

/// What a new window does once it has the project open: the files to show and the
/// commands to run in its Terminal. Written by the window that made the project.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Setup {
    pub open: Vec<PathBuf>,
    /// The Terminal tab's title, and the shell script it runs in the project.
    pub title: String,
    pub script: String,
    /// Git starts once this file is in the project (the generator made it).
    pub git_when: String,
}

fn setup_file(config: &Path, root: &Path) -> PathBuf {
    let name: String = root
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '_' })
        .collect();
    config.join("setup").join(format!("{name}.toml"))
}

impl Setup {
    pub fn save(&self, config: &Path, root: &Path) -> Result<(), String> {
        let f = setup_file(config, root);
        if let Some(d) = f.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        crate::project::write_file(&f, &toml::to_string(self).map_err(|e| e.to_string())?)
    }

    /// The setup waiting for `root`, taken: it runs once.
    pub fn take(config: &Path, root: &Path) -> Option<Setup> {
        let f = setup_file(config, root);
        let text = std::fs::read_to_string(&f).ok()?;
        std::fs::remove_file(&f).ok();
        toml::from_str(&text).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_know_each_other_and_setups_run_once() {
        let d = crate::project::test_dir("windows-list");
        register(&d, Some(Path::new("/shop")));
        // This program is not among the others; a window that ended is forgotten.
        assert!(others(&d).is_empty());
        std::fs::write(folder(&d).join("999999999"), "/blog").expect("w");
        assert!(others(&d).is_empty());
        assert!(!folder(&d).join("999999999").exists());
        unregister(&d);
        assert!(!folder(&d).join(std::process::id().to_string()).exists());

        let s = Setup {
            open: vec!["/shop/src/main.ts".into()],
            title: "Vite".into(),
            script: "npm create vite@latest . -- --template vanilla-ts\n".into(),
            git_when: "package.json".into(),
        };
        s.save(&d, Path::new("/shop")).expect("saved");
        assert_eq!(Setup::take(&d, Path::new("/shop")), Some(s));
        assert_eq!(Setup::take(&d, Path::new("/shop")), None);
        std::fs::remove_dir_all(d).ok();
    }
}
