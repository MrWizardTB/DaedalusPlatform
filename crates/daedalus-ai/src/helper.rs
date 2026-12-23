//! The helper: one program for every window of every Daedalus IDE of the user, which
//! holds the model while it is used. Windows talk to it over a local socket, one
//! question a line; it loads the model at the first question and ends after some
//! minutes with none, so the memory comes back.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use daedalus_platform::env::Env;
use serde::{Deserialize, Serialize};

use crate::engine::Engine;
use crate::task::Task;

/// The helper's option on the program's command line.
pub const OPTION: &str = "--daedalus-ai-helper";
/// It ends after this long without a question.
const IDLE: Duration = Duration::from_secs(5 * 60);
/// Threads for the model: enough for its speed, few enough that typing stays smooth.
pub const THREADS: &str = "2";

#[derive(Serialize, Deserialize)]
pub struct Answer {
    pub text: Option<String>,
    pub error: Option<String>,
}

/// Where windows find the helper. The number changes with the questions' form, so an
/// older helper never answers a newer IDE.
pub fn socket(env: &Env) -> PathBuf {
    const NAME: &str = "daedalus-ai-1.sock";
    match std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from) {
        Some(d) if d.is_absolute() => d.join(NAME),
        _ => crate::model::folder(env).with_file_name(NAME),
    }
}

/// When the program was started as the helper (`OPTION socket models`), runs it and
/// says `true`: the edition's `main` calls this first and returns.
pub fn main(args: &[String]) -> bool {
    if args.first().map(String::as_str) != Some(OPTION) {
        return false;
    }
    let (Some(socket), Some(models)) = (args.get(1), args.get(2)) else {
        return true;
    };
    #[cfg(unix)]
    if let Err(e) = serve(Path::new(socket), Path::new(models)) {
        eprintln!("Daedalus AI: {e}");
    }
    #[cfg(not(unix))]
    let _ = (socket, models);
    true
}

/// Runs the helper until it has been idle for a while.
#[cfg(unix)]
pub fn serve(socket: &Path, models: &Path) -> Result<(), String> {
    use std::os::unix::net::UnixListener;
    if let Some(d) = socket.parent() {
        std::fs::create_dir_all(d).ok();
    }
    // One helper: whoever holds the lock owns the socket, for as long as it runs. A
    // socket left by one that ended without cleaning up is taken over.
    let lock = std::fs::File::create(socket.with_extension("lock")).map_err(|e| e.to_string())?;
    if lock.try_lock().is_err() {
        return Ok(());
    }
    std::fs::remove_file(socket).ok();
    let listener = UnixListener::bind(socket).map_err(|e| format!("{}: {e}", socket.display()))?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let mut engine: Option<Engine> = None;
    let mut last = Instant::now();
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false).ok();
                answer_one(stream, &mut engine, models);
                last = Instant::now();
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if last.elapsed() > IDLE {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(200)),
        }
    }
    std::fs::remove_file(socket).ok();
    drop(lock);
    Ok(())
}

#[cfg(unix)]
fn answer_one(stream: std::os::unix::net::UnixStream, engine: &mut Option<Engine>, models: &Path) {
    let mut line = String::new();
    let Ok(mut out) = stream.try_clone() else { return };
    if BufReader::new(&stream).read_line(&mut line).is_err() {
        return;
    }
    let reply = match serde_json::from_str::<Task>(&line) {
        Ok(task) => match engine_for(engine, models) {
            Ok(e) => {
                // Asked between tokens: a window that went away (the user typed on)
                // stops the answer.
                let mut gone = || window_left(&stream);
                match e.answer(&task.ask(), task.most(), &mut gone) {
                    Ok(text) => Answer {
                        text: Some(task.clean(&text)),
                        error: None,
                    },
                    Err(e) => Answer {
                        text: None,
                        error: Some(e),
                    },
                }
            }
            Err(e) => Answer {
                text: None,
                error: Some(e),
            },
        },
        Err(e) => Answer {
            text: None,
            error: Some(format!("not a question: {e}")),
        },
    };
    if let Ok(text) = serde_json::to_string(&reply) {
        writeln!(out, "{text}").ok();
    }
}

fn engine_for<'a>(engine: &'a mut Option<Engine>, models: &Path) -> Result<&'a mut Engine, String> {
    if engine.is_none() {
        *engine = Some(Engine::load(models)?);
    }
    engine.as_mut().ok_or_else(|| "no model".to_string())
}

/// Whether the window closed its end: after its question it sends nothing, so a read
/// that does not wait finds either nothing yet, or the end.
#[cfg(unix)]
fn window_left(stream: &std::os::unix::net::UnixStream) -> bool {
    use std::io::Read;
    let mut b = [0u8; 1];
    if stream.set_nonblocking(true).is_err() {
        return false;
    }
    let mut s = stream;
    let gone = matches!(s.read(&mut b), Ok(0));
    stream.set_nonblocking(false).ok();
    gone
}
