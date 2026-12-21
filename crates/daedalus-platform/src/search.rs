//! Every file of the project, and text in them.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use daedalus_text::search::{Options, find_all};

use crate::project;

const MAX_FILES: usize = 60_000;
const MAX_HITS: usize = 5_000;
const MAX_SIZE: u64 = 2 * 1024 * 1024;

/// The files worth finding: not ignored by Git and not made by a tool.
pub fn files(root: &Path, generated: &[&'static str]) -> Vec<PathBuf> {
    let repo = git2::Repository::discover(root).ok();
    let mut out = Vec::new();
    let mut todo = vec![root.to_path_buf()];
    while let Some(dir) = todo.pop() {
        for e in project::list(&dir) {
            let link = e.path.is_symlink();
            if e.dir && (link || generated.contains(&e.name.as_str())) {
                continue;
            }
            if repo
                .as_ref()
                .is_some_and(|r| r.is_path_ignored(&e.path).unwrap_or(false))
            {
                continue;
            }
            if e.dir {
                todo.push(e.path);
            } else {
                out.push(e.path);
                if out.len() >= MAX_FILES {
                    return out;
                }
            }
        }
    }
    out.sort();
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub path: PathBuf,
    /// From 0.
    pub line: usize,
    /// Characters in the line.
    pub start: usize,
    pub end: usize,
    pub text: String,
}

/// Text in files. `stop` ends it early, when a newer search began.
pub fn in_files(files: &[PathBuf], what: &str, o: Options, stop: &Arc<AtomicBool>) -> Vec<Hit> {
    let mut out = Vec::new();
    for path in files {
        if stop.load(Ordering::Relaxed) || out.len() >= MAX_HITS {
            break;
        }
        if path.metadata().map_or(true, |m| m.len() > MAX_SIZE) {
            continue;
        }
        let Ok(text) = project::read_text(path) else { continue };
        out.extend(in_text(path, &text, what, o, MAX_HITS - out.len()));
    }
    out
}

pub fn in_text(path: &Path, text: &str, what: &str, o: Options, max: usize) -> Vec<Hit> {
    let mut out = Vec::new();
    let (mut line, mut line_start) = (0, 0);
    for r in find_all(text, what, o, max) {
        while let Some(n) = text[line_start..r.start].find('\n') {
            line_start += n + 1;
            line += 1;
        }
        let end = text[r.start..].find('\n').map_or(text.len(), |n| r.start + n);
        let whole = text[line_start..end].trim_end_matches('\r');
        let start = text[line_start..r.start].chars().count();
        out.push(Hit {
            path: path.to_path_buf(),
            line,
            start,
            end: start + text[r.start..r.end.min(end)].chars().count(),
            text: whole.chars().take(start.max(100) + 200).collect(),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_lines_and_columns() {
        let hits = in_text(Path::new("a"), "one\ntwo é one\r\n\none", "one", Options::default(), 9);
        let at: Vec<_> = hits.iter().map(|h| (h.line, h.start, h.end)).collect();
        assert_eq!(at, [(0, 0, 3), (1, 6, 9), (3, 0, 3)]);
        assert_eq!(hits[1].text, "two é one");
    }

    #[test]
    fn ignored_and_generated_files_are_left_out() {
        let d = project::test_dir("files");
        git2::Repository::init(&d).expect("git");
        for f in ["a.txt", "out.log", "deps/x.txt", "src/b.txt"] {
            project::create(&d, f, false).expect("made");
        }
        std::fs::write(d.join(".gitignore"), "*.log\n").expect("w");
        let names: Vec<_> = files(&d, &["deps"])
            .iter()
            .map(|p| p.strip_prefix(&d).expect("inside").display().to_string())
            .collect();
        assert_eq!(names, [".gitignore", "a.txt", "src/b.txt"]);
        std::fs::remove_dir_all(d).ok();
    }
}
