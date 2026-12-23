//! The models Daedalus AI can run, where they are kept, and how they get there.
//!
//! Each model is one GGUF file, run on the CPU by llama.cpp's server. It is fetched
//! once from an exact revision and checked against its SHA-256 before it is used, or
//! taken from a file already on the computer when that file is the same, byte for byte.
//! The models keep their own names: "Daedalus AI" is the feature, not a model.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use daedalus_platform::env::Env;

pub const NAME: &str = "Daedalus AI";

/// One model: its file, where it comes from, and what it is.
pub struct Model {
    /// Stable, for the settings.
    pub id: &'static str,
    /// Its own name, as its makers give it.
    pub name: &'static str,
    pub by: &'static str,
    pub license: &'static str,
    /// One line on what it is good for, from trying it.
    pub good_at: &'static str,
    /// Its folder among the user's models.
    pub folder: &'static str,
    pub file: &'static str,
    pub url: &'static str,
    pub size: u64,
    pub sha256: &'static str,
    pub page: &'static str,
}

/// The first is the one used when none was chosen.
pub const MODELS: [Model; 3] = [
    Model {
        id: "qwen2.5-coder-1.5b",
        name: "Qwen2.5-Coder-1.5B-Instruct",
        by: "Qwen (Alibaba Cloud)",
        license: "Apache-2.0",
        good_at: "The best here at code: explains it, finds problems, writes tests and code.",
        folder: "qwen2.5-coder-1.5b",
        file: "qwen2.5-coder-1.5b-instruct-q4_k_m.gguf",
        url: "https://huggingface.co/Qwen/Qwen2.5-Coder-1.5B-Instruct-GGUF/resolve/f86cb2c1fa58255f8052cc32aeede1b7482d4361/qwen2.5-coder-1.5b-instruct-q4_k_m.gguf",
        size: 1_117_320_768,
        sha256: "cc324af070c2ecbfd324a30884d2f951a7ff756aba85cb811a6ec436933bb046",
        page: "https://huggingface.co/Qwen/Qwen2.5-Coder-1.5B-Instruct",
    },
    Model {
        id: "qwen2.5-0.5b",
        name: "Qwen2.5-0.5B-Instruct",
        by: "Qwen (Alibaba Cloud)",
        license: "Apache-2.0",
        good_at: "About twice as fast, a third of the memory; short answers, weaker at code.",
        folder: "qwen2.5-0.5b",
        file: "qwen2.5-0.5b-instruct-q4_k_m.gguf",
        url: "https://huggingface.co/Qwen/Qwen2.5-0.5B-Instruct-GGUF/resolve/9217f5db79a29953eb74d5343926648285ec7e67/qwen2.5-0.5b-instruct-q4_k_m.gguf",
        size: 491_400_032,
        sha256: "74a4da8c9fdbcd15bd1f6d01d621410d31c6fc00986f5eb687824e7b93d7a9db",
        page: "https://huggingface.co/Qwen/Qwen2.5-0.5B-Instruct",
    },
    Model {
        id: "smollm2-360m",
        name: "SmolLM2-360M-Instruct",
        by: "Hugging Face",
        license: "Apache-2.0",
        good_at: "The smallest and quickest; fine for one-line comments, not for questions.",
        // Where 1.0.2 kept it, so a model already downloaded is found.
        folder: "daedalus-ai-360m",
        file: "smollm2-360m-instruct-q8_0.gguf",
        url: "https://huggingface.co/HuggingFaceTB/SmolLM2-360M-Instruct-GGUF/resolve/593b5a2e04c8f3e4ee880263f93e0bd2901ad47f/smollm2-360m-instruct-q8_0.gguf",
        size: 386_404_992,
        sha256: "48ab3034d0dd401fbc721eb1df3217902fee7dab9078992d66431f09b7750201",
        page: "https://huggingface.co/HuggingFaceTB/SmolLM2-360M-Instruct",
    },
];

pub fn by_id(id: &str) -> Option<&'static Model> {
    MODELS.iter().find(|m| m.id == id)
}

/// Where the models are kept: one copy for every Daedalus IDE of the user.
pub fn root(env: &Env) -> PathBuf {
    let shared = env.data.parent().map_or_else(|| env.data.clone(), Path::to_path_buf);
    shared.join("models")
}

pub fn path(env: &Env, m: &Model) -> PathBuf {
    root(env).join(m.folder).join(m.file)
}

/// Whether its file is there, whole (checked when it came).
pub fn installed(env: &Env, m: &Model) -> bool {
    std::fs::metadata(path(env, m)).is_ok_and(|f| f.len() == m.size)
}

/// The models on this computer, in the order of [`MODELS`].
pub fn installed_models(env: &Env) -> Vec<&'static Model> {
    MODELS.iter().filter(|m| installed(env, m)).collect()
}

/// Takes a model off the computer.
pub fn remove(env: &Env, m: &Model) -> Result<(), String> {
    let dir = root(env).join(m.folder);
    if dir.exists() {
        std::fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    Ok(())
}

/// Takes the model from a file already on the computer, when it is the same file: the
/// size and the SHA-256 must be the model's. Linked when it can be (no second copy on
/// the disk), copied otherwise. The file chosen is never changed. Slow (it reads the
/// whole file): run it off the UI thread.
pub fn take_from(env: &Env, m: &Model, from: &Path) -> Result<(), String> {
    take_into(m, from, &path(env, m))
}

fn take_into(m: &Model, from: &Path, to: &Path) -> Result<(), String> {
    // The file itself, not a link to it: a link moved into the models folder may no
    // longer lead anywhere.
    let from = &std::fs::canonicalize(from).map_err(|e| format!("{}: {e}", from.display()))?;
    let size = std::fs::metadata(from)
        .map_err(|e| format!("{}: {e}", from.display()))?
        .len();
    if size != m.size {
        return Err(format!(
            "{} is not {}: it has {size} bytes, the model {}.",
            from.display(),
            m.name,
            m.size
        ));
    }
    let sum = sha256(from)?;
    if sum != m.sha256 {
        return Err(format!(
            "{} is not the published {}: its SHA-256 differs.",
            from.display(),
            m.name
        ));
    }
    let dir = to.parent().ok_or("no folder")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let part = dir.join(format!("{}.part", m.file));
    std::fs::remove_file(&part).ok();
    if std::fs::hard_link(from, &part).is_err() {
        std::fs::copy(from, &part).map_err(|e| format!("{}: {e}", part.display()))?;
    }
    std::fs::rename(&part, to).map_err(|e| e.to_string())
}

/// A download in progress, followed from the UI.
#[derive(Clone)]
pub struct Download {
    pub model: &'static Model,
    pub done: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
    /// `Some` when it ended: `Ok` with the file checked, or why not.
    pub result: Arc<Mutex<Option<Result<(), String>>>>,
}

impl Download {
    /// Fetches the model with curl (or wget) into a part file, going on from where an
    /// earlier try stopped; it becomes the real file only once its SHA-256 is right.
    /// One window at a time: the others are told.
    pub fn start(env: &Env, model: &'static Model) -> Result<Self, String> {
        let dir = root(env).join(model.folder);
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let lock = std::fs::File::create(dir.join(".lock")).map_err(|e| e.to_string())?;
        if lock.try_lock().is_err() {
            return Err(format!("Another Daedalus window is downloading {}.", model.name));
        }
        let d = Download {
            model,
            done: Arc::new(AtomicU64::new(0)),
            stop: Arc::new(AtomicBool::new(false)),
            result: Arc::new(Mutex::new(None)),
        };
        let (env, me) = (env.clone(), d.clone());
        std::thread::spawn(move || {
            let r = me.run(&env);
            drop(lock);
            if let Ok(mut slot) = me.result.lock() {
                *slot = Some(r);
            }
        });
        Ok(d)
    }

    pub fn cancel(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    pub fn ended(&self) -> Option<Result<(), String>> {
        self.result.lock().ok()?.clone()
    }

    /// From 0 to 1.
    pub fn part(&self) -> f32 {
        (self.done.load(Ordering::Relaxed) as f64 / self.model.size.max(1) as f64) as f32
    }

    fn run(&self, env: &Env) -> Result<(), String> {
        let m = self.model;
        let to = path(env, m);
        if installed(env, m) {
            return Ok(());
        }
        let part = to.with_file_name(format!("{}.part", m.file));
        // A part longer than the model is not a beginning of it.
        if std::fs::metadata(&part).is_ok_and(|f| f.len() > m.size) {
            std::fs::remove_file(&part).ok();
        }
        // A part already whole (its check or its renaming was cut short) is only checked.
        if std::fs::metadata(&part).map_or(true, |f| f.len() < m.size) {
            self.fetch(env, &part)?;
        }
        let sum = sha256(&part)?;
        if sum != m.sha256 {
            std::fs::remove_file(&part).ok();
            return Err(format!(
                "{} came back changed (SHA-256 {sum}); it was not kept.",
                m.file
            ));
        }
        std::fs::rename(&part, &to).map_err(|e| e.to_string())?;
        self.done.store(m.size, Ordering::Relaxed);
        Ok(())
    }

    fn fetch(&self, env: &Env, part: &Path) -> Result<(), String> {
        let m = self.model;
        let out = part.as_os_str().to_owned();
        let (program, args): (PathBuf, Vec<std::ffi::OsString>) = if let Some(curl) = env.find("curl") {
            (
                curl,
                vec![
                    "--fail".into(),
                    "--location".into(),
                    "--silent".into(),
                    "--show-error".into(),
                    // Goes on from what the part file has.
                    "--continue-at".into(),
                    "-".into(),
                    "--output".into(),
                    out,
                    m.url.into(),
                ],
            )
        } else if let Some(wget) = env.find("wget") {
            (
                wget,
                vec![
                    "--quiet".into(),
                    "--continue".into(),
                    "--output-document".into(),
                    out,
                    m.url.into(),
                ],
            )
        } else {
            return Err("Neither curl nor wget is installed; one of them fetches the model.".into());
        };
        let mut child = daedalus_platform::process::quiet(&program, &args)?;
        loop {
            if self.stop.load(Ordering::Relaxed) {
                child.kill().ok();
                child.wait().ok();
                // The part is kept: the next download goes on from it.
                return Err("The download was stopped. The next one goes on from there.".into());
            }
            let now = std::fs::metadata(part).map_or(0, |f| f.len());
            self.done.store(now.min(m.size), Ordering::Relaxed);
            match child.try_wait() {
                Ok(Some(s)) if s.success() => return Ok(()),
                Ok(Some(_)) => {
                    let mut why = String::new();
                    if let Some(mut e) = child.stderr.take() {
                        std::io::Read::read_to_string(&mut e, &mut why).ok();
                    }
                    return Err(format!("{} did not download. {}", m.file, why.trim()));
                }
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(200)),
                Err(e) => return Err(e.to_string()),
            }
        }
    }
}

/// The SHA-256 of a file, by the system's sha256sum.
fn sha256(path: &Path) -> Result<String, String> {
    let out = daedalus_platform::process::tool("sha256sum", &[path.as_os_str()])?;
    out.split_whitespace()
        .next()
        .map(str::to_string)
        .ok_or_else(|| "sha256sum said nothing".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_model_is_named_and_pinned() {
        let mut ids = std::collections::HashSet::new();
        for m in &MODELS {
            assert!(ids.insert(m.id), "{} twice", m.id);
            assert_eq!(m.sha256.len(), 64);
            // An exact revision, never a branch that can move.
            assert!(m.url.contains("/resolve/") && !m.url.contains("/resolve/main/"));
            assert!(m.url.ends_with(m.file));
            assert!(m.file.ends_with(".gguf"));
        }
        assert_eq!(MODELS[0].id, "qwen2.5-coder-1.5b");
        assert_eq!(by_id("smollm2-360m").map(|m| m.folder), Some("daedalus-ai-360m"));
    }

    #[test]
    fn only_the_same_file_is_taken() {
        let dir = std::env::temp_dir().join(format!("daedalus-ai-take-{}", std::process::id()));
        std::fs::create_dir_all(&dir).ok();
        let other = dir.join("other.gguf");
        std::fs::write(&other, b"not a model").ok();
        let to = dir.join("models").join(MODELS[1].file);
        let e = take_into(&MODELS[1], &other, &to).expect_err("a different file");
        assert!(e.contains("is not"), "{e}");
        assert!(!to.exists());
        std::fs::remove_dir_all(&dir).ok();
    }
}
