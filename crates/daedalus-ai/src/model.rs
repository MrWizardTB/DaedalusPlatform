//! Which model Daedalus AI is, where it is kept, and how it gets there.
//!
//! Daedalus AI is SmolLM2-360M-Instruct by Hugging Face (Apache-2.0), 8-bit, run on
//! the CPU. Its files are fetched once, from the exact revisions below, and checked
//! against their SHA-256 before they are used.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use daedalus_platform::env::Env;

pub const NAME: &str = "Daedalus AI";
/// What it is made from, and its licence, as the settings and About say it.
pub const BASED_ON: &str = "SmolLM2-360M-Instruct by Hugging Face, Apache-2.0";

/// One file of the model: where it comes from, its size and its SHA-256.
pub struct File {
    pub name: &'static str,
    pub url: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

pub const FILES: [File; 2] = [
    File {
        name: "smollm2-360m-instruct-q8_0.gguf",
        url: "https://huggingface.co/HuggingFaceTB/SmolLM2-360M-Instruct-GGUF/resolve/593b5a2e04c8f3e4ee880263f93e0bd2901ad47f/smollm2-360m-instruct-q8_0.gguf",
        size: 386_404_992,
        sha256: "48ab3034d0dd401fbc721eb1df3217902fee7dab9078992d66431f09b7750201",
    },
    File {
        name: "tokenizer.json",
        url: "https://huggingface.co/HuggingFaceTB/SmolLM2-360M-Instruct/resolve/a10cc1512eabd3dde888204e902eca88bddb4951/tokenizer.json",
        size: 2_104_556,
        sha256: "9ca9acddb6525a194ec8ac7a87f24fbba7232a9a15ffa1af0c1224fcd888e47c",
    },
];

/// All the files, in bytes: what the download costs.
pub fn download_size() -> u64 {
    FILES.iter().map(|f| f.size).sum()
}

/// Where the model is kept: one copy for every Daedalus IDE of the user.
pub fn folder(env: &Env) -> PathBuf {
    let shared = env.data.parent().map_or_else(|| env.data.clone(), Path::to_path_buf);
    shared.join("models").join("daedalus-ai-360m")
}

/// Whether every file is there, whole (checked when it was fetched).
pub fn installed(env: &Env) -> bool {
    let dir = folder(env);
    FILES
        .iter()
        .all(|f| std::fs::metadata(dir.join(f.name)).is_ok_and(|m| m.len() == f.size))
}

/// Takes the model off the computer.
pub fn remove(env: &Env) -> Result<(), String> {
    let dir = folder(env);
    if dir.exists() {
        std::fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    Ok(())
}

/// A download in progress, followed from the UI.
#[derive(Clone)]
pub struct Download {
    pub done: Arc<AtomicU64>,
    pub total: u64,
    stop: Arc<AtomicBool>,
    /// `Some` when it ended: `Ok` with every file checked, or why not.
    pub result: Arc<Mutex<Option<Result<(), String>>>>,
}

impl Download {
    /// Fetches the files that are missing, with curl (or wget), each into a part file
    /// that becomes the real one only once its SHA-256 is right. One window at a time:
    /// the others are told.
    pub fn start(env: &Env) -> Result<Self, String> {
        let dir = folder(env);
        if let Some(d) = dir.parent() {
            std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        let lock = std::fs::File::create(dir.with_extension("lock")).map_err(|e| e.to_string())?;
        if lock.try_lock().is_err() {
            return Err("Another Daedalus window is downloading Daedalus AI.".into());
        }
        let d = Download {
            done: Arc::new(AtomicU64::new(0)),
            total: download_size(),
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
        (self.done.load(Ordering::Relaxed) as f64 / self.total.max(1) as f64) as f32
    }

    fn run(&self, env: &Env) -> Result<(), String> {
        let dir = folder(env);
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let mut before = 0;
        for f in &FILES {
            let to = dir.join(f.name);
            if std::fs::metadata(&to).is_ok_and(|m| m.len() == f.size) {
                before += f.size;
                self.done.store(before, Ordering::Relaxed);
                continue;
            }
            let part = dir.join(format!("{}.part", f.name));
            std::fs::remove_file(&part).ok();
            self.fetch(env, f, &part, before)?;
            let sum = sha256(&part)?;
            if sum != f.sha256 {
                std::fs::remove_file(&part).ok();
                return Err(format!(
                    "{} came back changed (SHA-256 {sum}); it was not kept.",
                    f.name
                ));
            }
            std::fs::rename(&part, &to).map_err(|e| e.to_string())?;
            before += f.size;
            self.done.store(before, Ordering::Relaxed);
        }
        Ok(())
    }

    fn fetch(&self, env: &Env, f: &File, part: &Path, before: u64) -> Result<(), String> {
        let out = part.as_os_str().to_owned();
        let (program, args): (PathBuf, Vec<std::ffi::OsString>) = if let Some(curl) = env.find("curl") {
            (
                curl,
                vec![
                    "--fail".into(),
                    "--location".into(),
                    "--silent".into(),
                    "--show-error".into(),
                    "--output".into(),
                    out,
                    f.url.into(),
                ],
            )
        } else if let Some(wget) = env.find("wget") {
            (
                wget,
                vec!["--quiet".into(), "--output-document".into(), out, f.url.into()],
            )
        } else {
            return Err("Neither curl nor wget is installed; one of them fetches the model.".into());
        };
        let mut child = daedalus_platform::process::quiet(&program, &args)?;
        loop {
            if self.stop.load(Ordering::Relaxed) {
                child.kill().ok();
                child.wait().ok();
                std::fs::remove_file(part).ok();
                return Err("The download was stopped.".into());
            }
            let now = std::fs::metadata(part).map_or(0, |m| m.len());
            self.done.store(before + now.min(f.size), Ordering::Relaxed);
            match child.try_wait() {
                Ok(Some(s)) if s.success() => return Ok(()),
                Ok(Some(_)) => {
                    let mut why = String::new();
                    if let Some(mut e) = child.stderr.take() {
                        std::io::Read::read_to_string(&mut e, &mut why).ok();
                    }
                    std::fs::remove_file(part).ok();
                    return Err(format!("{} did not download. {}", f.name, why.trim()));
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
    fn the_model_is_named_and_pinned() {
        assert_eq!(download_size(), 388_509_548);
        for f in &FILES {
            assert_eq!(f.sha256.len(), 64);
            // An exact revision, never a branch that can move.
            assert!(f.url.contains("/resolve/") && !f.url.contains("/resolve/main/"));
        }
    }
}
