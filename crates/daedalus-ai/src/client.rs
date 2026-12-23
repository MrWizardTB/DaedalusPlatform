//! A window's side: ask the helper, starting it when it is not there yet.

use std::io::{BufRead, BufReader, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use daedalus_platform::env::Env;

use crate::helper::{Answer, OPTION, THREADS, socket};
use crate::task::Task;

/// What `ask` says when it was cancelled.
pub const CANCELLED: &str = "cancelled";

/// Asks Daedalus AI. Blocks until the answer, an error, or `cancel`: run it off the
/// UI thread. A cancelled question ends the helper's work on it too.
#[cfg(unix)]
pub fn ask(env: &Env, task: &Task, cancel: &Arc<AtomicBool>) -> Result<String, String> {
    if !crate::model::installed(env) {
        return Err("Daedalus AI is not downloaded yet: Settings › Tools › Daedalus AI.".into());
    }
    // A helper that was ending as the question came is started again, once.
    match ask_once(env, task, cancel) {
        Err(Ended) => ask_once(env, task, cancel).map_err(|_| "Daedalus AI ended without an answer.".to_string())?,
        Ok(r) => r,
    }
}

/// The helper closed before it answered.
#[cfg(unix)]
struct Ended;

#[cfg(unix)]
fn ask_once(env: &Env, task: &Task, cancel: &Arc<AtomicBool>) -> Result<Result<String, String>, Ended> {
    use std::os::unix::net::UnixStream;
    let path = socket(env);
    let stream = match UnixStream::connect(&path) {
        Ok(s) => s,
        Err(_) => {
            let models = crate::model::folder(env);
            let args = [OPTION.into(), path.as_os_str().to_owned(), models.into_os_string()];
            if let Err(e) = daedalus_platform::process::start_detached(&args, &[("RAYON_NUM_THREADS", THREADS)]) {
                return Ok(Err(format!("Daedalus AI did not start: {e}")));
            }
            let started = Instant::now();
            loop {
                if let Ok(s) = UnixStream::connect(&path) {
                    break s;
                }
                if cancel.load(Ordering::Relaxed) {
                    return Ok(Err(CANCELLED.into()));
                }
                if started.elapsed() > Duration::from_secs(10) {
                    return Ok(Err("Daedalus AI did not start.".into()));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    };
    let e = |e: std::io::Error| e.to_string();
    let question = match serde_json::to_string(task) {
        Ok(q) => q,
        Err(err) => return Ok(Err(err.to_string())),
    };
    let sent = stream.try_clone().and_then(|mut out| writeln!(out, "{question}"));
    if sent.is_err() {
        return Err(Ended);
    }
    // Waits in steps, so a cancel is noticed: closing the socket tells the helper.
    if let Err(err) = stream.set_read_timeout(Some(Duration::from_millis(100))) {
        return Ok(Err(e(err)));
    }
    let mut reader = BufReader::new(&stream);
    let mut line = String::new();
    let started = Instant::now();
    loop {
        if cancel.load(Ordering::Relaxed) {
            stream.shutdown(std::net::Shutdown::Both).ok();
            return Ok(Err(CANCELLED.into()));
        }
        match reader.read_line(&mut line) {
            Ok(0) => return Err(Ended),
            Ok(_) if line.ends_with('\n') => break,
            Ok(_) => {}
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                // The first answer also loads the model: give it time.
                if started.elapsed() > Duration::from_secs(90) {
                    return Ok(Err("Daedalus AI took too long.".into()));
                }
            }
            Err(err) => return Ok(Err(e(err))),
        }
    }
    Ok(match serde_json::from_str::<Answer>(&line) {
        Ok(Answer { text: Some(t), .. }) => Ok(t),
        Ok(Answer { error: Some(e), .. }) => Err(e),
        Ok(_) => Err("no answer".into()),
        Err(err) => Err(err.to_string()),
    })
}

#[cfg(not(unix))]
pub fn ask(_env: &Env, _task: &Task, _cancel: &Arc<AtomicBool>) -> Result<String, String> {
    Err("Daedalus AI runs on Linux and macOS for now.".into())
}
