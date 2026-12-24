//! Where things are: the user's folders, the IDE's own files, and programs.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The folders of one product. Each product and version line has its own, so
/// two Daedalus IDEs never share settings.
#[derive(Clone, Debug, Default)]
pub struct Env {
    pub config: PathBuf,
    pub data: PathBuf,
    pub cache: PathBuf,
    /// What was installed with the IDE (language servers, models).
    pub bundled: PathBuf,
    /// Folders installed with the IDE that come after the user's PATH.
    pub tail: Vec<PathBuf>,
    pub home: PathBuf,
    path: Vec<PathBuf>,
    /// A folder of programs that comes before all others: the one the open project
    /// was made with, such as a version of a runtime.
    first: Option<PathBuf>,
}

fn dir(var: &str, home: &Path, fallback: &str) -> PathBuf {
    match std::env::var_os(var).map(PathBuf::from) {
        Some(p) if p.is_absolute() => p,
        _ => home.join(fallback),
    }
}

impl Env {
    /// `product` is a folder name such as "Web1.0".
    pub fn new(product: &str) -> Self {
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
            .unwrap_or_default();
        let own = |base: PathBuf| base.join("Daedalus").join(product);
        let (config, data, cache) = if cfg!(windows) {
            let roaming = dir("APPDATA", &home, "AppData/Roaming");
            let local = dir("LOCALAPPDATA", &home, "AppData/Local");
            (own(roaming), own(local.clone()), own(local).join("cache"))
        } else if cfg!(target_os = "macos") {
            let lib = home.join("Library");
            (
                own(lib.join("Application Support")).join("config"),
                own(lib.join("Application Support")),
                own(lib.join("Caches")),
            )
        } else {
            (
                own(dir("XDG_CONFIG_HOME", &home, ".config")),
                own(dir("XDG_DATA_HOME", &home, ".local/share")),
                own(dir("XDG_CACHE_HOME", &home, ".cache")),
            )
        };
        let bundled = std::env::var_os("DAEDALUS_BUNDLED").map(PathBuf::from).or_else(|| {
            let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
            let base = exe.parent()?;
            ["../lib", "lib", "../Resources/lib"]
                .iter()
                .map(|p| base.join(p))
                .find(|p| p.join("bundled.toml").exists())
        });
        let path = std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).collect())
            .unwrap_or_default();
        Self {
            config,
            data,
            cache,
            bundled: bundled.unwrap_or_default(),
            tail: Vec::new(),
            home,
            path,
            first: None,
        }
    }

    /// An app started from the desktop does not get the PATH of a terminal.
    /// Asks the login shell for it; slow, so call it off the UI thread.
    pub fn shell_path(home: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        if cfg!(unix)
            && let Some(shell) = std::env::var_os("SHELL")
            && let Ok(mut child) = Command::new(shell)
                .args(["-ilc", "printf '\\n__PATH__%s\\n' \"$PATH\""])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
        {
            let until = Instant::now() + Duration::from_secs(4);
            while matches!(child.try_wait(), Ok(None)) {
                if Instant::now() > until {
                    child.kill().ok();
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            if let Ok(o) = child.wait_with_output() {
                let text = String::from_utf8_lossy(&o.stdout);
                if let Some(p) = text.lines().find_map(|l| l.strip_prefix("__PATH__")) {
                    out = std::env::split_paths(p).collect();
                }
            }
        }
        out.extend([
            home.join(".local/bin"),
            "/usr/local/bin".into(),
            "/opt/homebrew/bin".into(),
        ]);
        out
    }

    pub fn add_path(&mut self, more: Vec<PathBuf>) {
        for p in more {
            if p.is_absolute() && !self.path.contains(&p) {
                self.path.push(p);
            }
        }
    }

    /// Puts folders that were installed with the IDE (relative to it) after the
    /// user's PATH, as plugins ask: their programs serve a computer that lacks them.
    pub fn add_bundled_path(&mut self, relative: &[&str]) {
        for r in relative {
            if let Some(d) = self.bundled(r).filter(|d| d.is_dir())
                && !self.tail.contains(&d)
            {
                self.tail.push(d);
            }
        }
    }

    /// The PATH programs are given: the user's, then the folders that plugins brought
    /// with the IDE.
    pub fn path_var(&self) -> std::ffi::OsString {
        std::env::join_paths(self.search_path()).unwrap_or_default()
    }

    /// Puts a folder of programs before all others, or takes it away.
    pub fn put_first(&mut self, dir: Option<PathBuf>) {
        self.first = dir.filter(|d| d.is_absolute() && d.is_dir());
    }

    pub fn first(&self) -> Option<&Path> {
        self.first.as_deref()
    }

    fn search_path(&self) -> Vec<PathBuf> {
        let mut all: Vec<PathBuf> = self.first.iter().cloned().collect();
        all.extend(self.path.iter().filter(|p| Some(*p) != self.first.as_ref()).cloned());
        for d in &self.tail {
            if !all.contains(d) {
                all.push(d.clone());
            }
        }
        all
    }

    /// A program on the PATH, or the IDE's own last. Never one from the current folder.
    pub fn find(&self, name: &str) -> Option<PathBuf> {
        let names: Vec<String> = if cfg!(windows) {
            ["exe", "cmd", "bat"].iter().map(|e| format!("{name}.{e}")).collect()
        } else {
            vec![name.to_string()]
        };
        self.search_path()
            .iter()
            .filter(|p| p.is_absolute())
            .flat_map(|p| names.iter().map(move |n| p.join(n)))
            .find(|p| is_program(p))
    }

    /// A file that was installed with the IDE.
    pub fn bundled(&self, relative: &str) -> Option<PathBuf> {
        if self.bundled.as_os_str().is_empty() {
            return None;
        }
        Some(self.bundled.join(relative)).filter(|p| p.exists())
    }

    /// `~/Projects/x` instead of the whole path.
    pub fn short(&self, path: &Path) -> String {
        match path.strip_prefix(&self.home) {
            Ok(p) if !self.home.as_os_str().is_empty() => {
                if p.as_os_str().is_empty() {
                    "~".into()
                } else {
                    format!("~/{}", p.display())
                }
            }
            _ => path.display().to_string(),
        }
    }
}

fn is_program(p: &Path) -> bool {
    let Ok(m) = p.metadata() else { return false };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        m.is_file() && m.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    m.is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(unix)]
    fn the_folder_put_first_wins_and_goes_away() {
        use std::os::unix::fs::PermissionsExt;
        let base = std::env::temp_dir().join(format!("daedalus-first-{}", std::process::id()));
        let (a, b) = (base.join("a"), base.join("b"));
        for d in [&a, &b] {
            std::fs::create_dir_all(d).unwrap();
            let p = d.join("tool");
            std::fs::write(&p, "#!/bin/sh\n").unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let mut env = Env::new("Test");
        env.path = vec![a.clone(), b.clone()];
        assert_eq!(env.find("tool"), Some(a.join("tool")));
        env.put_first(Some(b.clone()));
        assert_eq!(env.find("tool"), Some(b.join("tool")));
        let path: Vec<PathBuf> = std::env::split_paths(&env.path_var()).collect();
        assert_eq!(path, vec![b.clone(), a.clone()]);
        env.put_first(None);
        assert_eq!(env.find("tool"), Some(a.join("tool")));
        // Not a folder: nothing changes.
        env.put_first(Some(base.join("none")));
        assert_eq!(env.first(), None);
        std::fs::remove_dir_all(&base).ok();
    }
}
