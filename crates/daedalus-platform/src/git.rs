//! Git. Reading uses libgit2; everything that writes or talks to a server
//! uses the user's own `git`, so hooks, signing and logins keep working.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use git2::{BranchType, DiffOptions, Repository, Status, StatusOptions};

use crate::env::Env;
use crate::ext::Launch;
use crate::process;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Modified,
    Added,
    Deleted,
    Renamed,
    Untracked,
    Conflict,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileChange {
    pub path: PathBuf,
    pub kind: Kind,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RepoState {
    pub root: PathBuf,
    pub branch: String,
    /// Commits only here, and only on the server.
    pub ahead: usize,
    pub behind: usize,
    pub upstream: bool,
    pub changes: Vec<FileChange>,
    /// Name, is it on a server, newest first.
    pub branches: Vec<(String, bool)>,
    /// A merge or rebase waits for the user.
    pub busy: Option<&'static str>,
    pub has_commits: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Commit {
    pub id: String,
    pub summary: String,
    pub message: String,
    pub author: String,
    /// Seconds since 1970.
    pub time: i64,
    pub parents: Vec<String>,
    pub refs: Vec<String>,
}

/// How the lines of a file differ from the last commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineMark {
    Added,
    Changed,
    /// Lines are missing above this one.
    Removed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    pub old: std::ops::Range<usize>,
    pub new: std::ops::Range<usize>,
}

pub fn state(root: &Path) -> Option<RepoState> {
    let repo = Repository::discover(root).ok()?;
    let work = repo.workdir()?.to_path_buf();
    let head = repo.head().ok();
    let branch = match &head {
        Some(h) if h.is_branch() => h.shorthand().unwrap_or("HEAD").to_string(),
        Some(h) => h.target().map(|t| t.to_string()[..8].to_string()).unwrap_or_default(),
        None => repo
            .find_reference("HEAD")
            .ok()
            .and_then(|r| {
                r.symbolic_target()
                    .map(|t| t.trim_start_matches("refs/heads/").to_string())
            })
            .unwrap_or_else(|| "main".into()),
    };
    let (mut ahead, mut behind, mut upstream) = (0, 0, false);
    if let Ok(local) = repo.find_branch(&branch, BranchType::Local)
        && let Ok(up) = local.upstream()
        && let (Some(a), Some(b)) = (local.get().target(), up.get().target())
    {
        upstream = true;
        (ahead, behind) = repo.graph_ahead_behind(a, b).unwrap_or_default();
    }
    let mut opts = StatusOptions::new();
    opts.include_untracked(true)
        .recurse_untracked_dirs(true)
        .renames_head_to_index(true);
    let mut changes = Vec::new();
    if let Ok(all) = repo.statuses(Some(&mut opts)) {
        for s in all.iter() {
            let st = s.status();
            let Ok(rel) = std::str::from_utf8(s.path_bytes()) else {
                continue;
            };
            let kind = if st.is_conflicted() {
                Kind::Conflict
            } else if st.intersects(Status::WT_DELETED | Status::INDEX_DELETED) {
                Kind::Deleted
            } else if st.contains(Status::INDEX_NEW) {
                Kind::Added
            } else if st.contains(Status::WT_NEW) {
                Kind::Untracked
            } else if st.intersects(Status::INDEX_RENAMED | Status::WT_RENAMED) {
                Kind::Renamed
            } else if st.intersects(
                Status::INDEX_MODIFIED | Status::WT_MODIFIED | Status::WT_TYPECHANGE | Status::INDEX_TYPECHANGE,
            ) {
                Kind::Modified
            } else {
                continue;
            };
            changes.push(FileChange {
                path: work.join(rel),
                kind,
            });
        }
    }
    let mut branches: Vec<(i64, String, bool)> = Vec::new();
    if let Ok(all) = repo.branches(None) {
        for (b, t) in all.flatten() {
            let Ok(Some(name)) = b.name() else { continue };
            if name.ends_with("/HEAD") {
                continue;
            }
            let when = b.get().peel_to_commit().map_or(0, |c| c.time().seconds());
            branches.push((when, name.to_string(), t == BranchType::Remote));
        }
    }
    branches.sort_by(|a, b| a.2.cmp(&b.2).then(b.0.cmp(&a.0)).then(a.1.cmp(&b.1)));
    let busy = match repo.state() {
        git2::RepositoryState::Merge => Some("Merging"),
        git2::RepositoryState::Rebase
        | git2::RepositoryState::RebaseInteractive
        | git2::RepositoryState::RebaseMerge => Some("Rebasing"),
        git2::RepositoryState::CherryPick => Some("Cherry-picking"),
        git2::RepositoryState::Revert => Some("Reverting"),
        _ => None,
    };
    Some(RepoState {
        root: work,
        branch,
        ahead,
        behind,
        upstream,
        changes,
        branches: branches.into_iter().map(|b| (b.1, b.2)).collect(),
        busy,
        has_commits: head.is_some(),
    })
}

/// The file as it was in the last commit.
pub fn head_text(path: &Path) -> Option<String> {
    let repo = Repository::discover(path.parent()?).ok()?;
    let rel = path.strip_prefix(repo.workdir()?).ok()?;
    text_at(&repo, "HEAD", rel)
}

fn text_at(repo: &Repository, rev: &str, rel: &Path) -> Option<String> {
    let tree = repo.revparse_single(rev).ok()?.peel_to_tree().ok()?;
    let blob = tree.get_path(rel).ok()?.to_object(repo).ok()?.peel_to_blob().ok()?;
    String::from_utf8(blob.content().to_vec())
        .ok()
        .map(|t| t.replace("\r\n", "\n"))
}

/// The lines that differ, from 0.
pub fn hunks(old: &str, new: &str) -> Vec<Hunk> {
    let mut o = DiffOptions::new();
    o.context_lines(0);
    let Ok(p) = git2::Patch::from_buffers(old.as_bytes(), None, new.as_bytes(), None, Some(&mut o)) else {
        return Vec::new();
    };
    let range = |start: u32, len: u32| {
        // Git counts from 1, and an empty side names the line before it.
        let s = if len == 0 { start } else { start.saturating_sub(1) } as usize;
        s..s + len as usize
    };
    (0..p.num_hunks())
        .filter_map(|i| p.hunk(i).ok())
        .map(|(h, _)| Hunk {
            old: range(h.old_start(), h.old_lines()),
            new: range(h.new_start(), h.new_lines()),
        })
        .collect()
}

pub fn marks(hunks: &[Hunk]) -> BTreeMap<usize, LineMark> {
    let mut out = BTreeMap::new();
    for h in hunks {
        if h.new.is_empty() {
            out.insert(h.new.start, LineMark::Removed);
        }
        for l in h.new.clone() {
            out.insert(
                l,
                if h.old.is_empty() {
                    LineMark::Added
                } else {
                    LineMark::Changed
                },
            );
        }
    }
    out
}

pub fn log(root: &Path, max: usize) -> Vec<Commit> {
    let read = || -> Result<Vec<Commit>, git2::Error> {
        let repo = Repository::discover(root)?;
        let mut refs: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for r in repo.references()?.flatten() {
            if let (Some(name), Ok(c)) = (r.shorthand(), r.peel_to_commit())
                && !name.ends_with("/HEAD")
                && name != "stash"
            {
                refs.entry(c.id().to_string()).or_default().push(name.to_string());
            }
        }
        let mut walk = repo.revwalk()?;
        walk.push_head()?;
        walk.push_glob("refs/heads/*")?;
        walk.set_sorting(git2::Sort::TOPOLOGICAL | git2::Sort::TIME)?;
        let mut out = Vec::new();
        for id in walk.flatten().take(max) {
            let c = repo.find_commit(id)?;
            let id = id.to_string();
            out.push(Commit {
                refs: refs.remove(&id).unwrap_or_default(),
                id,
                summary: c.summary().unwrap_or_default().to_string(),
                message: c.message().unwrap_or_default().trim().to_string(),
                author: c.author().name().unwrap_or_default().to_string(),
                time: c.time().seconds(),
                parents: c.parent_ids().map(|p| p.to_string()).collect(),
            });
        }
        Ok(out)
    };
    read().unwrap_or_default()
}

/// The files of a commit, with their text before and after.
/// The commits of `from` that `to` does not have, newest first: what a merge of
/// `from` into `to` would bring.
pub fn only_in(root: &Path, from: &str, to: &str, max: usize) -> Result<Vec<Commit>, String> {
    let read = || -> Result<Vec<Commit>, git2::Error> {
        let repo = Repository::discover(root)?;
        let mut walk = repo.revwalk()?;
        walk.push(repo.revparse_single(from)?.peel_to_commit()?.id())?;
        walk.hide(repo.revparse_single(to)?.peel_to_commit()?.id())?;
        walk.set_sorting(git2::Sort::TOPOLOGICAL | git2::Sort::TIME)?;
        let mut out = Vec::new();
        for id in walk.flatten().take(max) {
            let c = repo.find_commit(id)?;
            out.push(Commit {
                id: id.to_string(),
                summary: c.summary().unwrap_or_default().to_string(),
                message: c.message().unwrap_or_default().trim().to_string(),
                author: c.author().name().unwrap_or_default().to_string(),
                time: c.time().seconds(),
                parents: c.parent_ids().map(|p| p.to_string()).collect(),
                refs: Vec::new(),
            });
        }
        Ok(out)
    };
    read().map_err(|e| e.message().to_string())
}

pub fn commit_files(root: &Path, id: &str) -> Vec<(FileChange, String, String)> {
    let read = || -> Result<Vec<(FileChange, String, String)>, git2::Error> {
        let repo = Repository::discover(root)?;
        let c = repo.revparse_single(id)?.peel_to_commit()?;
        let new = c.tree()?;
        let old = c.parent(0).ok().and_then(|p| p.tree().ok());
        let diff = repo.diff_tree_to_tree(old.as_ref(), Some(&new), None)?;
        let work = repo.workdir().unwrap_or(root).to_path_buf();
        let text = |id: git2::Oid| {
            repo.find_blob(id)
                .ok()
                .and_then(|b| String::from_utf8(b.content().to_vec()).ok())
                .unwrap_or_default()
        };
        Ok(diff
            .deltas()
            .filter_map(|d| {
                let path = d.new_file().path().or(d.old_file().path())?;
                let kind = match d.status() {
                    git2::Delta::Added => Kind::Added,
                    git2::Delta::Deleted => Kind::Deleted,
                    git2::Delta::Renamed => Kind::Renamed,
                    _ => Kind::Modified,
                };
                let change = FileChange {
                    path: work.join(path),
                    kind,
                };
                Some((change, text(d.old_file().id()), text(d.new_file().id())))
            })
            .collect())
    };
    read().unwrap_or_default()
}

/// Runs the user's `git`. Never asks for a password in the dark: it fails
/// and says so.
pub fn run(env: &Env, root: &Path, args: &[&str]) -> Result<String, String> {
    let git = env
        .find("git")
        .ok_or("Git is not installed. Install it and start the IDE again.")?;
    let mut l = Launch::new(git, args);
    l.env = vec![
        ("GIT_TERMINAL_PROMPT".into(), "0".into()),
        ("LC_ALL".into(), "C".into()),
    ];
    process::output(env, &l, root, Duration::from_secs(600)).map_err(|e| e.trim().to_string())
}

/// The name and e-mail Git writes into commits.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Identity {
    pub name: String,
    pub email: String,
}

/// Git's settings for every repository of the user, or of `file` (for tests).
fn scope(file: Option<&Path>) -> Vec<String> {
    match file {
        Some(f) => vec!["--file".into(), f.to_string_lossy().into_owned()],
        None => vec!["--global".into()],
    }
}

fn config(env: &Env, file: Option<&Path>, args: &[&str]) -> Result<String, String> {
    let mut all = vec!["config".to_string()];
    all.extend(scope(file));
    all.extend(args.iter().map(|a| (*a).to_string()));
    let all: Vec<&str> = all.iter().map(String::as_str).collect();
    run(env, &env.home, &all)
}

/// Who commits, as Git knows it for every repository. A value that is not set is empty.
pub fn identity(env: &Env, file: Option<&Path>) -> Identity {
    let get = |key| {
        config(env, file, &["--get", key])
            .map(|v| v.trim().to_string())
            .unwrap_or_default()
    };
    Identity {
        name: get("user.name"),
        email: get("user.email"),
    }
}

/// Writes what changed; an empty value is taken away.
pub fn set_identity(env: &Env, file: Option<&Path>, was: &Identity, now: &Identity) -> Result<(), String> {
    for (key, old, new) in [
        ("user.name", &was.name, &now.name),
        ("user.email", &was.email, &now.email),
    ] {
        let new = new.trim();
        if new == old.trim() {
            continue;
        }
        if new.is_empty() {
            // Not set already is as good as taken away.
            config(env, file, &["--unset", key]).or_else(|e| if e.is_empty() { Ok(String::new()) } else { Err(e) })?;
        } else {
            config(env, file, &[key, new])?;
        }
    }
    Ok(())
}

/// "git version 2.43.0", or nothing when Git is not installed.
pub fn version(env: &Env) -> Option<String> {
    run(env, &env.home, &["--version"]).ok().map(|v| v.trim().to_string())
}

/// Who wrote a line last.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Blame {
    pub id: String,
    pub author: String,
    pub time: i64,
    pub summary: String,
}

/// The author of every line of the file, as it is in the last commit.
pub fn blame(env: &Env, path: &Path) -> Option<Vec<Blame>> {
    let dir = path.parent()?;
    let name = path.file_name()?.to_string_lossy();
    let out = run(env, dir, &["blame", "--porcelain", "HEAD", "--", &name]).ok()?;
    Some(read_blame(&out))
}

fn read_blame(out: &str) -> Vec<Blame> {
    let mut known: BTreeMap<String, Blame> = BTreeMap::new();
    let mut lines = Vec::new();
    let mut now = Blame::default();
    for l in out.lines() {
        if l.starts_with('\t') {
            known.insert(now.id.clone(), now.clone());
            lines.push(now.clone());
        } else if let Some(t) = l.strip_prefix("author ") {
            now.author = t.into();
        } else if let Some(t) = l.strip_prefix("author-time ") {
            now.time = t.parse().unwrap_or(0);
        } else if let Some(t) = l.strip_prefix("summary ") {
            now.summary = t.into();
        } else if let Some(id) = l.split(' ').next()
            && id.len() >= 40
            && id.bytes().all(|b| b.is_ascii_hexdigit())
        {
            now = known.get(id).cloned().unwrap_or_else(|| Blame {
                id: id.into(),
                ..Blame::default()
            });
        }
    }
    lines
}

/// "3 days ago"
pub fn ago(time: i64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let s = (now - time).max(0);
    let say = |n: i64, what: &str| format!("{n} {what}{} ago", if n == 1 { "" } else { "s" });
    match s {
        0..60 => "just now".into(),
        60..3600 => say(s / 60, "minute"),
        3600..86_400 => say(s / 3600, "hour"),
        86_400..2_592_000 => say(s / 86_400, "day"),
        2_592_000..31_536_000 => say(s / 2_592_000, "month"),
        _ => say(s / 31_536_000, "year"),
    }
}

/// The line of the last commit that stands at `line` now; `None` if new.
pub fn old_line(hunks: &[Hunk], line: usize) -> Option<usize> {
    let mut by = 0isize;
    for h in hunks {
        if h.new.contains(&line) {
            return None;
        }
        if h.new.end <= line && h.new.start <= line {
            by += h.old.len() as isize - h.new.len() as isize;
        }
    }
    usize::try_from(line as isize + by).ok()
}

/// Commits exactly these files, whatever else is staged.
pub fn commit(env: &Env, repo: &RepoState, files: &[PathBuf], message: &str, amend: bool) -> Result<String, String> {
    let rel: Vec<String> = files
        .iter()
        .filter_map(|f| f.strip_prefix(&repo.root).ok())
        .map(|f| f.to_string_lossy().into_owned())
        .collect();
    let mut add = vec!["add", "-A", "--"];
    add.extend(rel.iter().map(String::as_str));
    if !rel.is_empty() {
        run(env, &repo.root, &add)?;
    }
    let mut args = vec!["commit", "-m", message];
    if amend {
        args.push("--amend");
    }
    // Git refuses to commit only some files while it finishes a merge.
    if !rel.is_empty() && repo.busy.is_none() {
        args.push("--only");
        args.push("--");
        args.extend(rel.iter().map(String::as_str));
    }
    run(env, &repo.root, &args)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::test_dir;

    #[test]
    fn lines_know_their_author() {
        let a = "a".repeat(40);
        let b = "b".repeat(40);
        let out = format!(
            "{a} 1 1 1\nauthor Kim\nauthor-time 60\nsummary First\nfilename x\n\tone\n{b} 2 2 1\nauthor Lo\nauthor-time 70\nsummary Two\nfilename x\n\ttwo\n{a} 2 3\n\tthree\n"
        );
        let l = read_blame(&out);
        assert_eq!(
            l.iter().map(|b| b.author.as_str()).collect::<Vec<_>>(),
            ["Kim", "Lo", "Kim"]
        );
        assert_eq!(l[2].summary, "First");
        // Lines after a new one and after a removed one find their old place.
        let h = hunks("a\nb\nc\nd\n", "a\nX\nb\nd\n");
        assert_eq!([0, 1, 2, 3].map(|l| old_line(&h, l)), [Some(0), None, Some(1), Some(3)]);
    }

    #[test]
    fn the_identity_is_read_and_written_where_it_is_asked() {
        let d = test_dir("identity");
        let file = d.join("gitconfig");
        let mut env = Env::new("test");
        env.add_path(vec!["/usr/bin".into()]);
        env.home = d.clone();
        // Nothing set yet: empty, not an error.
        assert_eq!(identity(&env, Some(&file)), Identity::default());
        let kim = Identity {
            name: "Kim Lo".into(),
            email: "kim@example.com".into(),
        };
        set_identity(&env, Some(&file), &Identity::default(), &kim).expect("write");
        assert_eq!(identity(&env, Some(&file)), kim);
        // Only what changed is written; an empty value is taken away.
        let only_name = Identity {
            name: "Kim".into(),
            email: String::new(),
        };
        set_identity(&env, Some(&file), &kim, &only_name).expect("write");
        assert_eq!(identity(&env, Some(&file)), only_name);
        // Taking away what is not there is no failure.
        set_identity(&env, Some(&file), &kim, &only_name).expect("again");
        assert!(version(&env).is_some_and(|v| v.starts_with("git version")));
    }

    fn repo(name: &str) -> (Env, PathBuf) {
        let d = test_dir(name);
        let mut env = Env::new("test");
        env.add_path(vec!["/usr/bin".into()]);
        for a in [
            &["init", "-q", "-b", "main"][..],
            &["config", "user.name", "t"],
            &["config", "user.email", "t@localhost"],
            &["config", "commit.gpgsign", "false"],
        ] {
            run(&env, &d, a).expect("git");
        }
        (env, d)
    }

    #[test]
    fn a_branch_knows_what_the_other_has_not() {
        let (env, d) = repo("only-in");
        let c = |m: &str| {
            std::fs::write(d.join(m), m).expect("write");
            run(&env, &d, &["add", m]).expect("add");
            run(&env, &d, &["commit", "-q", "-m", m]).expect("commit");
        };
        c("one");
        run(&env, &d, &["switch", "-q", "-c", "next"]).expect("branch");
        c("two");
        c("three");
        let new: Vec<_> = only_in(&d, "next", "main", 10)
            .expect("walk")
            .into_iter()
            .map(|c| c.summary)
            .collect();
        assert_eq!(new, ["three", "two"]);
        assert!(only_in(&d, "main", "next", 10).expect("walk").is_empty());
        assert!(only_in(&d, "nowhere", "main", 10).is_err());
    }

    #[test]
    fn only_the_chosen_files_are_committed() {
        let (env, d) = repo("commit");
        std::fs::write(d.join("a"), "1\n").expect("w");
        std::fs::write(d.join("b"), "1\n").expect("w");
        run(&env, &d, &["add", "b"]).expect("staged");
        let s = state(&d).expect("repo");
        assert_eq!((s.branch.as_str(), s.has_commits, s.changes.len()), ("main", false, 2));
        commit(&env, &s, &[d.join("a")], "first", false).expect("committed");
        let s = state(&d).expect("repo");
        assert_eq!(
            s.changes,
            [FileChange {
                path: d.join("b"),
                kind: Kind::Added
            }]
        );
        std::fs::remove_file(d.join("a")).expect("rm");
        commit(&env, &s, &[d.join("a")], "gone", false).expect("deletion");
        let log = log(&d, 10);
        assert_eq!(
            log.iter().map(|c| c.summary.as_str()).collect::<Vec<_>>(),
            ["gone", "first"]
        );
        assert_eq!(log[0].refs, ["main"]);
        assert_eq!(commit_files(&d, &log[0].id)[0].0.kind, Kind::Deleted);
        std::fs::remove_dir_all(d).ok();
    }

    #[test]
    fn marks_follow_the_lines() {
        let h = hunks("a\nb\nc\nd\n", "a\nB\nc\nx\ny\n");
        assert_eq!(h.len(), 2);
        let m = marks(&h);
        assert_eq!(m.get(&1), Some(&LineMark::Changed));
        assert_eq!(m.len(), 3);
        assert_eq!(marks(&hunks("a\nb\n", "a\n")).get(&1), Some(&LineMark::Removed));
        assert_eq!(marks(&hunks("a\n", "a\nb\n")).get(&1), Some(&LineMark::Added));
    }
}
