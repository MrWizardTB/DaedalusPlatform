//! The opened folder: its files, and changes to them.

use std::cmp::Ordering;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

use crate::ext::{Registry, RunConfig};

/// The project's own settings folder, like the code meant to be shared.
pub const SETTINGS_DIR: &str = ".daedalus";
const RUN_FILE: &str = "run.toml";
/// Larger files are not opened as text.
pub const MAX_TEXT: u64 = 20 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Project {
    pub root: PathBuf,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub dir: bool,
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct RunFile {
    #[serde(default, rename = "run")]
    runs: Vec<RunConfig>,
}

impl Project {
    pub fn open(root: &Path) -> Result<Self, String> {
        let root = root.canonicalize().map_err(|e| format!("{}: {e}", root.display()))?;
        if !root.is_dir() {
            return Err(format!("{} is not a folder", root.display()));
        }
        let name = root
            .file_name()
            .map_or_else(|| "/".into(), |n| n.to_string_lossy().into_owned());
        Ok(Self { root, name })
    }

    /// Up to two letters for the project's badge.
    pub fn initials(&self) -> String {
        initials(&self.name)
    }

    pub fn relative<'a>(&self, path: &'a Path) -> &'a Path {
        path.strip_prefix(&self.root).unwrap_or(path)
    }

    pub fn read(&self, relative: &str) -> Option<String> {
        fs::read_to_string(self.root.join(relative)).ok()
    }

    pub fn has(&self, relative: &str) -> bool {
        self.root.join(relative).exists()
    }

    /// The saved configurations; an error when the file is there but cannot be read.
    pub fn saved_runs(&self) -> Result<Vec<RunConfig>, String> {
        let path = self.root.join(SETTINGS_DIR).join(RUN_FILE);
        let text = match fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(format!("{SETTINGS_DIR}/{RUN_FILE}: {e}")),
        };
        toml::from_str::<RunFile>(&text)
            .map(|f| f.runs)
            .map_err(|e| format!("{SETTINGS_DIR}/{RUN_FILE} is not valid: {}", e.message()))
    }

    /// Writes the configurations that are not found or temporary. A file that cannot
    /// be read is left alone, so that nothing in it is lost.
    pub fn save_runs(&self, runs: &[RunConfig]) -> Result<(), String> {
        self.saved_runs()
            .map_err(|e| format!("{e}. Correct or delete it, then save again."))?;
        let file = RunFile {
            runs: runs.iter().filter(|r| !r.found && !r.temporary).cloned().collect(),
        };
        let text = toml::to_string_pretty(&file).map_err(|e| e.to_string())?;
        let dir = self.root.join(SETTINGS_DIR);
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        write_file(&dir.join(RUN_FILE), &text)
    }

    /// Saved configurations first, then what the plugins find and nobody saved (by
    /// name, or as the same thing under another name), and why the saved ones could
    /// not be read.
    pub fn runs(&self, registry: &Registry) -> (Vec<RunConfig>, Option<String>) {
        let (mut out, problem) = match self.saved_runs() {
            Ok(r) => (r, None),
            Err(e) => (Vec::new(), Some(e)),
        };
        for t in &registry.run_types {
            for mut c in t.detect(self) {
                if !out.iter().any(|o| o.name == c.name || o.same_as(&c)) {
                    c.found = true;
                    out.push(c);
                }
            }
        }
        (out, problem)
    }
}

pub fn initials(name: &str) -> String {
    let mut parts = name.split(|c: char| !c.is_alphanumeric()).filter(|p| !p.is_empty());
    let first = parts.next().unwrap_or("?");
    let mut out: String = first.chars().take(1).collect();
    match parts.next() {
        Some(p) => out.extend(p.chars().take(1)),
        None => out.extend(first.chars().skip(1).find(|c| c.is_uppercase())),
    }
    out.to_uppercase()
}

/// Names the user leaves out of the project (Settings › File Types).
static IGNORED: std::sync::RwLock<Vec<String>> = std::sync::RwLock::new(Vec::new());

/// The names, or `*` patterns, that [`list`] leaves out besides `.git`.
pub fn set_ignored(names: &[String]) {
    if let Ok(mut i) = IGNORED.write() {
        *i = names.to_vec();
    }
}

/// What [`set_ignored`] was given last.
pub fn list_ignored() -> Vec<String> {
    IGNORED.read().map(|i| i.clone()).unwrap_or_default()
}

fn ignored(name: &str) -> bool {
    matches!(name, ".git" | ".DS_Store")
        || IGNORED.read().is_ok_and(|i| {
            i.iter()
                .any(|p| p == name || (p.contains('*') && crate::ext::fits(p, name)))
        })
}

/// Folders first, then by name as a person counts ("2" before "10").
pub fn list(dir: &Path) -> Vec<Entry> {
    let mut out: Vec<Entry> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| !e.file_name().to_str().is_some_and(ignored))
        .map(|e| {
            let path = e.path();
            Entry {
                dir: path.is_dir(),
                name: e.file_name().to_string_lossy().into_owned(),
                path,
            }
        })
        .collect();
    out.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| natural(&a.name, &b.name)));
    out
}

pub fn natural(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(p), Some(q)) if p.is_ascii_digit() && q.is_ascii_digit() => {
                let take = |i: &mut std::iter::Peekable<std::str::Chars<'_>>| {
                    let mut n = 0u64;
                    while let Some(d) = i.peek().and_then(|c| c.to_digit(10)) {
                        n = n.saturating_mul(10).saturating_add(u64::from(d));
                        i.next();
                    }
                    n
                };
                match take(&mut x).cmp(&take(&mut y)) {
                    Ordering::Equal => {}
                    o => return o,
                }
            }
            (Some(p), Some(q)) => {
                match p.to_lowercase().cmp(q.to_lowercase()) {
                    Ordering::Equal => {}
                    o => return o,
                }
                x.next();
                y.next();
            }
        }
    }
}

pub fn modified(path: &Path) -> Option<SystemTime> {
    path.metadata().and_then(|m| m.modified()).ok()
}

/// The text of a file, or why it cannot be shown as text.
pub fn read_text(path: &Path) -> Result<String, String> {
    let size = path.metadata().map_err(|e| e.to_string())?.len();
    if size > MAX_TEXT {
        return Err(format!("This file is too large to open ({} MB)", size / 1024 / 1024));
    }
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    if bytes.iter().take(8000).any(|b| *b == 0) {
        return Err("This is not a text file".into());
    }
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").map(<[u8]>::to_vec).unwrap_or(bytes);
    String::from_utf8(bytes).map_err(|_| "This file is not UTF-8".into())
}

/// Does the file start with a UTF-8 byte-order mark? [`read_text`] leaves it out.
pub fn has_bom(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 3];
    fs::File::open(path).and_then(|mut f| f.read_exact(&mut head)).is_ok() && head == *b"\xEF\xBB\xBF"
}

/// Writes beside the file first, so a crash never leaves half a file. A link
/// stays a link, and the file keeps its permissions.
pub fn write_file(path: &Path, text: &str) -> Result<(), String> {
    let real = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let fail = |e: std::io::Error| format!("{} was not saved: {e}", path.display());
    let name = real.file_name().unwrap_or_default().to_string_lossy();
    let temp = real.with_file_name(format!(".{name}.daedalus-{}", std::process::id()));
    let done = fs::write(&temp, text).and_then(|()| {
        if let Ok(m) = real.metadata() {
            fs::set_permissions(&temp, m.permissions())?;
        }
        fs::rename(&temp, &real)
    });
    if done.is_err() {
        fs::remove_file(&temp).ok();
        // A folder that may not be written to can still hold a writable file.
        return fs::write(&real, text).map_err(fail);
    }
    Ok(())
}

/// A new file or folder. `name` may hold folders ("ui/button.ts").
pub fn create(dir: &Path, name: &str, folder: bool) -> Result<PathBuf, String> {
    let path = inside(dir, name)?;
    if path.exists() {
        return Err(format!("{name} already exists"));
    }
    if folder {
        fs::create_dir_all(&path).map_err(|e| e.to_string())?;
    } else {
        if let Some(p) = path.parent() {
            fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        fs::write(&path, "").map_err(|e| e.to_string())?;
    }
    Ok(path)
}

pub fn rename(path: &Path, name: &str) -> Result<PathBuf, String> {
    let to = inside(path.parent().unwrap_or(path), name)?;
    if to.exists() {
        return Err(format!("{name} already exists"));
    }
    fs::rename(path, &to).map_err(|e| e.to_string())?;
    Ok(to)
}

fn inside(dir: &Path, name: &str) -> Result<PathBuf, String> {
    let name = name.trim();
    let rel = Path::new(name);
    let plain = rel.components().all(|c| matches!(c, Component::Normal(_)));
    if name.is_empty() || !plain {
        return Err("Type a name without \"..\" and without a leading slash".into());
    }
    Ok(dir.join(rel))
}

/// Moves to a folder of the IDE instead of deleting for good; the caller can
/// put it back.
pub fn to_trash(path: &Path, trash: &Path) -> Result<PathBuf, String> {
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = trash.join(stamp.to_string());
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let to = dir.join(path.file_name().unwrap_or_default());
    if fs::rename(path, &to).is_err() {
        // Another disk: copy, then remove.
        copy(path, &to).map_err(|e| e.to_string())?;
        let gone = if path.is_dir() {
            fs::remove_dir_all(path)
        } else {
            fs::remove_file(path)
        };
        gone.map_err(|e| e.to_string())?;
    }
    Ok(to)
}

pub fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    if from.symlink_metadata()?.is_dir() {
        fs::create_dir_all(to)?;
        for e in fs::read_dir(from)? {
            let e = e?;
            copy(&e.path(), &to.join(e.file_name()))?;
        }
        Ok(())
    } else {
        fs::copy(from, to).map(drop)
    }
}

/// A free folder for scratch data in tests.
#[doc(hidden)]
pub fn test_dir(name: &str) -> PathBuf {
    // Tests run side by side, often several under one name: each gets its own folder.
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("daedalus-{name}-{}-{n}", std::process::id()));
    fs::remove_dir_all(&dir).ok();
    fs::create_dir_all(&dir).ok();
    dir.canonicalize().unwrap_or(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn badges_are_short() {
        assert_eq!(initials("demo-rust"), "DR");
        assert_eq!(initials("myShop"), "MS");
        assert_eq!(initials("site"), "S");
        assert_eq!(initials("__"), "?");
    }

    #[test]
    fn files_are_listed_as_people_count() {
        let mut v = vec!["b10", "B2", "a"];
        v.sort_by(|a, b| natural(a, b));
        assert_eq!(v, ["a", "B2", "b10"]);
    }

    #[test]
    fn new_files_stay_in_their_folder() {
        let d = test_dir("create");
        assert!(create(&d, "../x", false).is_err());
        assert!(create(&d, "/x", false).is_err());
        let f = create(&d, "ui/button.ts", false).expect("made");
        assert!(f.is_file());
        assert!(create(&d, "ui/button.ts", false).is_err());
        let t = to_trash(&f, &d.join("trash")).expect("moved");
        assert!(!f.exists() && t.is_file());
        fs::remove_dir_all(d).ok();
    }

    #[test]
    fn run_configurations_are_shared_as_a_small_file() {
        let d = test_dir("runs");
        let p = Project::open(&d).expect("opens");
        let run = RunConfig {
            name: "dev".into(),
            kind: "script".into(),
            target: "dev".into(),
            ..RunConfig::default()
        };
        let found = RunConfig {
            name: "x".into(),
            found: true,
            ..run.clone()
        };
        p.save_runs(&[run.clone(), found]).expect("saved");
        assert_eq!(p.saved_runs(), Ok(vec![run.clone()]));
        // A file of 1.0.4 still reads, and new fields come back as they were.
        fs::write(
            d.join(".daedalus/run.toml"),
            "[[run]]\nname = \"dev\"\nkind = \"npm\"\ntarget = \"dev\"\nenv = [[\"PORT\", \"3000\"]]\n",
        )
        .expect("w");
        let old = p.saved_runs().expect("reads");
        assert_eq!(old[0].env, vec![("PORT".to_string(), "3000".to_string())]);
        let mut full = run.clone();
        full.options.insert("manager".into(), "pnpm".into());
        full.parallel = true;
        full.before = vec!["build".into()];
        full.env_file = ".env".into();
        p.save_runs(std::slice::from_ref(&full)).expect("saved");
        assert_eq!(p.saved_runs(), Ok(vec![full]));
        // A broken file is reported and not overwritten.
        fs::write(d.join(".daedalus/run.toml"), "[[run]\nname =").expect("w");
        assert!(p.saved_runs().is_err());
        assert!(p.save_runs(std::slice::from_ref(&run)).is_err());
        assert_eq!(
            fs::read_to_string(d.join(".daedalus/run.toml")).expect("r"),
            "[[run]\nname ="
        );
        fs::remove_dir_all(d).ok();
    }

    #[cfg(unix)]
    #[test]
    fn saving_keeps_links_and_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let d = test_dir("save");
        let f = d.join("run.sh");
        fs::write(&f, "a").expect("w");
        fs::set_permissions(&f, fs::Permissions::from_mode(0o755)).expect("p");
        std::os::unix::fs::symlink(&f, d.join("link")).expect("l");
        write_file(&d.join("link"), "b").expect("saved");
        assert_eq!(fs::read_to_string(&f).expect("r"), "b");
        assert!(d.join("link").is_symlink());
        assert_eq!(f.metadata().expect("m").permissions().mode() & 0o777, 0o755);
        fs::remove_dir_all(d).ok();
    }
}
