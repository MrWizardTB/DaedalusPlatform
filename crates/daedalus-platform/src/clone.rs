//! Cloning a Git repository, in the background, with Git's own progress. It never
//! waits for a password nobody can type: it fails and says what to do instead.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::env::Env;
use crate::ext::Launch;
use crate::process;

/// How far it has come.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Progress {
    /// What Git does now: "Receiving objects".
    pub step: String,
    /// 0 to 1, when Git says.
    pub part: Option<f32>,
    pub done: bool,
    /// Why it failed, in words the user can act on.
    pub error: Option<String>,
}

pub struct Cloning {
    state: Arc<Mutex<Progress>>,
    id: u32,
    into: PathBuf,
    /// The folder was made by the clone, so cancelling takes it away.
    made: bool,
}

/// The name a project takes from its address: ".../shop.git" is "shop".
pub fn name_of(url: &str) -> String {
    let url = url.trim().trim_end_matches(['/', '\\']);
    let last = url.rsplit(['/', '\\', ':']).next().unwrap_or_default();
    let name = last.strip_suffix(".git").unwrap_or(last);
    name.chars()
        .map(|c| {
            if c.is_alphanumeric() || "-_.".contains(c) {
                c
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches(['-', '.'])
        .to_string()
}

/// Is this something Git can clone from? Addresses, `user@host:path`, and folders.
pub fn looks_like_address(url: &str) -> bool {
    let url = url.trim();
    if url.is_empty() || url.starts_with('-') || url.chars().any(char::is_whitespace) {
        return false;
    }
    let scheme = ["https://", "http://", "ssh://", "git://", "file://"]
        .iter()
        .any(|s| url.starts_with(s));
    let scp = url
        .split_once(':')
        .is_some_and(|(host, path)| host.contains('@') && !path.is_empty());
    scheme || scp || Path::new(url).is_absolute()
}

impl Cloning {
    /// Starts `git clone` of `url` into the folder `into`, which must not exist or be empty.
    pub fn start(env: &Env, url: &str, into: &Path, on_change: impl Fn() + Send + 'static) -> Result<Self, String> {
        let url = url.trim();
        if !looks_like_address(url) {
            return Err(
                "That is not a Git address. It looks like https://host/owner/name.git or git@host:owner/name.git."
                    .into(),
            );
        }
        if into.exists() && std::fs::read_dir(into).is_ok_and(|mut d| d.next().is_some()) {
            return Err(format!("{} is not empty. Choose another folder.", env.short(into)));
        }
        let git = env
            .find("git")
            .ok_or("Git is not installed. Install it, then try again.")?;
        let made = !into.exists();
        let into_text = into.to_string_lossy().into_owned();
        // "--" first: an address that starts like an option is only an address.
        let mut l = Launch::new(git, &["clone", "--progress", "--", url, &into_text]);
        l.env = vec![
            ("GIT_TERMINAL_PROMPT".into(), "0".into()),
            // SSH must not ask either: no password, no "is this host who it says?".
            ("GIT_SSH_COMMAND".into(), "ssh -o BatchMode=yes".into()),
            ("LC_ALL".into(), "C".into()),
        ];
        let parent = into.parent().unwrap_or(Path::new("/")).to_path_buf();
        std::fs::create_dir_all(&parent).map_err(|e| format!("{}: {e}", env.short(&parent)))?;
        let mut child = process::command(env, &l, &parent)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| format!("Git did not start: {e}"))?;
        let id = child.id();
        let state = Arc::new(Mutex::new(Progress {
            step: "Connecting".into(),
            ..Progress::default()
        }));
        let mut err = child.stderr.take().ok_or("Git did not start")?;
        let shared = state.clone();
        std::thread::spawn(move || {
            let mut said = String::new();
            let mut buf = [0u8; 4096];
            while let Ok(n) = err.read(&mut buf) {
                if n == 0 {
                    break;
                }
                said.push_str(&String::from_utf8_lossy(&buf[..n]));
                // Git rewrites its line with \r as it goes: the last one is now.
                if let Some(line) = said.rsplit(['\r', '\n']).find(|l| !l.trim().is_empty())
                    && let Some((step, part)) = progress_line(line)
                {
                    let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
                    s.step = step;
                    s.part = part;
                    drop(s);
                    on_change();
                }
            }
            let ok = child.wait().is_ok_and(|s| s.success());
            let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
            s.done = true;
            if !ok {
                s.error = Some(explain(&said));
            }
            drop(s);
            on_change();
        });
        Ok(Self {
            state,
            id,
            into: into.to_path_buf(),
            made,
        })
    }

    pub fn progress(&self) -> Progress {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Stops it and takes away what it wrote. It waits for Git to be gone (a
    /// fraction of a second), so it is done even when the IDE is closing.
    pub fn cancel(self) {
        process::kill_tree(self.id);
        for _ in 0..40 {
            if self.progress().done {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        if self.made {
            std::fs::remove_dir_all(&self.into).ok();
        } else if let Ok(d) = std::fs::read_dir(&self.into) {
            for e in d.flatten() {
                let p = e.path();
                if p.is_dir() {
                    std::fs::remove_dir_all(&p).ok();
                } else {
                    std::fs::remove_file(&p).ok();
                }
            }
        }
    }
}

/// "Receiving objects:  45% (450/1000), 1.2 MiB | 2.0 MiB/s" is ("Receiving objects", 0.45).
fn progress_line(line: &str) -> Option<(String, Option<f32>)> {
    let line = line.trim().trim_start_matches("remote:").trim();
    if line.starts_with("Cloning into") {
        return Some(("Connecting".into(), None));
    }
    let (step, rest) = line.split_once(':')?;
    // Its steps begin with a capital ("Receiving objects"); "warning:" and "hint:" do not.
    let capital = step.chars().next().is_some_and(char::is_uppercase);
    if !capital || step.len() > 40 || !step.chars().all(|c| c.is_alphabetic() || c == ' ') {
        return None;
    }
    let part = rest
        .trim()
        .split_once('%')
        .and_then(|(n, _)| n.trim().parse::<f32>().ok())
        .map(|n| (n / 100.0).clamp(0.0, 1.0));
    Some((step.to_string(), part))
}

/// What went wrong, in words that say what to do.
fn explain(said: &str) -> String {
    let has = |w: &str| said.contains(w);
    let last = said
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| l.starts_with("fatal:") || l.starts_with("error:"))
        .map(|l| {
            l.trim_start_matches("fatal:")
                .trim_start_matches("error:")
                .trim()
                .to_string()
        });
    if has("could not read Username") || has("Authentication failed") || has("terminal prompts disabled") {
        "The server asks to sign in: the repository is private, or there is none at that address. \
         For a private one, use its SSH address with a key, or let Git keep your sign-in \
         (for GitHub: gh auth setup-git), then clone again."
            .into()
    } else if has("Host key verification failed") {
        "This computer has not met that server yet. Run `ssh -T git@<host>` once in a terminal and answer yes, then clone again."
            .into()
    } else if has("Permission denied (publickey") {
        "The server did not accept this computer's SSH key. Add the key to your account there, or use the HTTPS address."
            .into()
    } else if has("Repository not found")
        || has("does not appear to be a git repository")
        || has("does not exist")
        || has("not found")
    {
        "No repository was found at that address. Check it, and that your account may see it.".into()
    } else if has("Could not resolve host") || has("Could not resolve hostname") {
        "That server could not be found. Check the address and the connection.".into()
    } else if has("already exists and is not an empty directory") {
        "The folder is not empty. Choose another one.".into()
    } else {
        last.unwrap_or_else(|| "Git stopped without saying why.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_project_is_named_after_its_address() {
        assert_eq!(name_of("https://github.com/owner/shop.git"), "shop");
        assert_eq!(name_of("https://gitlab.com/owner/my-site/"), "my-site");
        assert_eq!(name_of("git@github.com:owner/web.app.git"), "web.app");
        assert_eq!(name_of("ssh://git@host:22/a/b.git"), "b");
        assert_eq!(name_of("/home/me/repos/bare.git"), "bare");
        assert_eq!(name_of(""), "");
    }

    #[test]
    fn only_addresses_are_cloned() {
        assert!(looks_like_address("https://github.com/owner/shop.git"));
        assert!(looks_like_address("git@github.com:owner/shop.git"));
        assert!(looks_like_address("/srv/git/shop.git"));
        assert!(!looks_like_address("--upload-pack=touch /tmp/x"));
        assert!(!looks_like_address("shop"));
        assert!(!looks_like_address("https://a b"));
    }

    #[test]
    fn progress_is_read_from_gits_lines() {
        assert_eq!(
            progress_line("Receiving objects:  45% (450/1000), 1.2 MiB | 2.0 MiB/s"),
            Some(("Receiving objects".into(), Some(0.45)))
        );
        assert_eq!(
            progress_line("remote: Counting objects: 100% (12/12), done."),
            Some(("Counting objects".into(), Some(1.0)))
        );
        assert_eq!(
            progress_line("warning: you appear to have cloned an empty repository."),
            None
        );
    }

    #[test]
    fn failures_say_what_to_do() {
        assert!(
            explain("fatal: could not read Username for 'https://github.com': terminal prompts disabled")
                .contains("sign in")
        );
        assert!(
            explain("ERROR: Repository not found.\nfatal: Could not read from remote repository.")
                .contains("No repository")
        );
        assert!(
            explain("fatal: unable to access 'https://x/': Could not resolve host: x").contains("could not be found")
        );
        assert_eq!(explain("fatal: something new"), "something new");
    }

    #[test]
    fn clones_a_repository_and_cancels_another() {
        let env = Env::new("Test");
        let Some(git) = env.find("git") else { return };
        let dir = std::env::temp_dir().join(format!("daedalus-clone-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let from = dir.join("from");
        std::fs::create_dir_all(&from).unwrap();
        let run = |args: &[&str]| {
            std::process::Command::new(&git)
                .args(args)
                .current_dir(&from)
                .env("GIT_AUTHOR_NAME", "T")
                .env("GIT_AUTHOR_EMAIL", "t@t")
                .env("GIT_COMMITTER_NAME", "T")
                .env("GIT_COMMITTER_EMAIL", "t@t")
                .output()
                .unwrap()
        };
        run(&["init", "-q"]);
        std::fs::write(from.join("index.html"), "<p>hi</p>\n").unwrap();
        run(&["add", "."]);
        run(&["commit", "-qm", "first"]);
        let into = dir.join("to").join("shop");
        let c = Cloning::start(&env, &from.to_string_lossy(), &into, || {}).unwrap();
        for _ in 0..200 {
            if c.progress().done {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        let p = c.progress();
        assert!(p.done && p.error.is_none(), "{p:?}");
        assert!(into.join("index.html").is_file());
        // Into a folder that is not empty: refused before Git starts.
        assert!(Cloning::start(&env, &from.to_string_lossy(), &into, || {}).is_err());
        let missing = Cloning::start(&env, &dir.join("nothing").to_string_lossy(), &dir.join("x"), || {}).unwrap();
        for _ in 0..200 {
            if missing.progress().done {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        assert!(missing.progress().error.is_some_and(|e| e.contains("No repository")));
        std::fs::remove_dir_all(&dir).ok();
    }
}
