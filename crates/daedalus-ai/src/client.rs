//! A window's side: ask the helper, starting it when it is not there yet, and get the
//! answer piece by piece.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use daedalus_platform::env::Env;

use crate::helper::{OPTION, Question, Reply, socket};
use crate::task::Task;

/// What `ask` and `stream` say when they were cancelled.
pub const CANCELLED: &str = "cancelled";
/// How long a silence may last: loading a model and reading a long question count.
const SILENCE: Duration = Duration::from_secs(180);

/// llama.cpp's server: the one that came with the IDE, or one on the PATH.
pub fn server_program(env: &Env) -> Option<PathBuf> {
    env.bundled("llama/llama-server")
        .filter(|p| p.is_file())
        .or_else(|| env.find("llama-server"))
}

/// Asks, and gives `on` each reply as it comes (a piece of the answer, a model
/// loading). Blocks until the end, an error, or `cancel`: run it off the UI thread. A
/// cancelled question stops the helper's work on it too.
#[cfg(unix)]
pub fn stream(env: &Env, q: &Question, cancel: &Arc<AtomicBool>, on: &mut dyn FnMut(Reply)) -> Result<(), String> {
    let Some(m) = crate::model::by_id(&q.model) else {
        return Err(format!("No model is called {}.", q.model));
    };
    if !crate::model::installed(env, m) {
        return Err(format!(
            "{} is not on this computer yet: Settings › Tools › Daedalus AI.",
            m.name
        ));
    }
    let Some(program) = server_program(env) else {
        return Err(
            "llama.cpp's server is missing: it comes with the IDE's package, or put llama-server on the PATH.".into(),
        );
    };
    // A helper that was ending as the question came is started again, once.
    let mut started = false;
    match once(env, q, cancel, on, &program, &mut started) {
        Err(Ended) if !started => once(env, q, cancel, on, &program, &mut started)
            .map_err(|_| "Daedalus AI ended without an answer.".to_string())?,
        Err(Ended) => Err("Daedalus AI ended without an answer.".into()),
        Ok(r) => r,
    }
}

#[cfg(not(unix))]
pub fn stream(_env: &Env, _q: &Question, _cancel: &Arc<AtomicBool>, _on: &mut dyn FnMut(Reply)) -> Result<(), String> {
    Err("Daedalus AI runs on Linux and macOS for now.".into())
}

/// A small job: the whole answer, cleaned as the task wants it.
pub fn ask(env: &Env, task: &Task, model: &str, cancel: &Arc<AtomicBool>) -> Result<String, String> {
    let q = Question {
        model: model.to_string(),
        messages: task.messages(),
        most: task.most(),
        quick: true,
    };
    let mut text = String::new();
    stream(env, &q, cancel, &mut |r| {
        if let Some(p) = r.piece {
            text.push_str(&p);
        }
    })?;
    Ok(task.clean(&text))
}

/// The helper closed before it answered.
struct Ended;

#[cfg(unix)]
fn once(
    env: &Env,
    q: &Question,
    cancel: &Arc<AtomicBool>,
    on: &mut dyn FnMut(Reply),
    program: &std::path::Path,
    started: &mut bool,
) -> Result<Result<(), String>, Ended> {
    use std::os::unix::net::UnixStream;
    let path = socket(env);
    let stream = match UnixStream::connect(&path) {
        Ok(s) => s,
        Err(_) => {
            *started = true;
            let args = [
                OPTION.into(),
                path.as_os_str().to_owned(),
                crate::model::root(env).into_os_string(),
                program.as_os_str().to_owned(),
            ];
            if let Err(e) = daedalus_platform::process::start_detached(&args, &[]) {
                return Ok(Err(format!("Daedalus AI did not start: {e}")));
            }
            let begun = Instant::now();
            loop {
                if let Ok(s) = UnixStream::connect(&path) {
                    break s;
                }
                if cancel.load(Ordering::Relaxed) {
                    return Ok(Err(CANCELLED.into()));
                }
                if begun.elapsed() > Duration::from_secs(10) {
                    return Ok(Err("Daedalus AI did not start.".into()));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    };
    let question = match serde_json::to_string(q) {
        Ok(t) => t,
        Err(e) => return Ok(Err(e.to_string())),
    };
    if stream
        .try_clone()
        .and_then(|mut out| writeln!(out, "{question}"))
        .is_err()
    {
        return Err(Ended);
    }
    // Waits in steps, so a cancel is noticed: closing the socket tells the helper.
    if let Err(e) = stream.set_read_timeout(Some(Duration::from_millis(100))) {
        return Ok(Err(e.to_string()));
    }
    let mut reader = BufReader::new(&stream);
    let mut line = Vec::new();
    let mut heard = Instant::now();
    let mut any = false;
    loop {
        if cancel.load(Ordering::Relaxed) {
            stream.shutdown(std::net::Shutdown::Both).ok();
            return Ok(Err(CANCELLED.into()));
        }
        // Bytes up to the end of the line: a timeout in the middle of a letter keeps
        // what came, and the rest is added on the next turn.
        match reader.read_until(b'\n', &mut line) {
            Ok(0) if !any => return Err(Ended),
            Ok(0) => return Ok(Err("Daedalus AI stopped in the middle of the answer.".into())),
            Ok(_) if line.ends_with(b"\n") => {
                any = true;
                heard = Instant::now();
                let r: Reply = match serde_json::from_slice(&line) {
                    Ok(r) => r,
                    Err(e) => return Ok(Err(e.to_string())),
                };
                line.clear();
                if let Some(e) = r.error {
                    return Ok(Err(e));
                }
                let done = r.done;
                on(r);
                if done {
                    return Ok(Ok(()));
                }
            }
            Ok(_) => {}
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                if heard.elapsed() > SILENCE {
                    return Ok(Err("Daedalus AI took too long.".into()));
                }
            }
            Err(e) => return Ok(Err(e.to_string())),
        }
    }
}
