//! The helper: one program for every window of every Daedalus IDE of the user. It
//! holds one model at a time in llama.cpp's server and passes questions to it; windows
//! talk to it over a local socket, one question a line, and get the answer back piece
//! by piece. It ends after some minutes with no question, and the server with it, so
//! the memory comes back.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use daedalus_platform::env::Env;
use serde::{Deserialize, Serialize};

use crate::server::{Message, Server};

/// The helper's option on the program's command line.
pub const OPTION: &str = "--daedalus-ai-helper";
/// It ends after this long without a question.
const IDLE: Duration = Duration::from_secs(5 * 60);

/// What a window asks.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Question {
    /// The model's id ([`crate::model::MODELS`]).
    pub model: String,
    pub messages: Vec<Message>,
    /// The longest answer, in tokens.
    pub most: usize,
    /// A small job (a comment): the model already loaded does it, whichever it is,
    /// rather than loading another.
    pub quick: bool,
}

/// One line of what the helper sends back: a piece of the answer, that a model is
/// loading, the end, or why not.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Reply {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub piece: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loading: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Said before the answer: why it may be slow.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    #[serde(default)]
    pub done: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Where windows find the helper. The number changes with the questions' form, so an
/// older helper never answers a newer IDE.
pub fn socket(env: &Env) -> PathBuf {
    const NAME: &str = "daedalus-ai-2.sock";
    match std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from) {
        Some(d) if d.is_absolute() => d.join(NAME),
        _ => crate::model::root(env).join(NAME),
    }
}

/// When the program was started as the helper (`OPTION socket models server`), runs it
/// and says `true`: the edition's `main` calls this first and returns.
pub fn main(args: &[String]) -> bool {
    if args.first().map(String::as_str) != Some(OPTION) {
        return false;
    }
    let (Some(socket), Some(models), Some(server)) = (args.get(1), args.get(2), args.get(3)) else {
        return true;
    };
    #[cfg(unix)]
    if let Err(e) = serve(Path::new(socket), Path::new(models), Path::new(server)) {
        eprintln!("Daedalus AI: {e}");
    }
    #[cfg(not(unix))]
    let _ = (socket, models, server);
    true
}

/// Runs the helper until it has been idle for a while.
#[cfg(unix)]
pub fn serve(socket: &Path, models: &Path, program: &Path) -> Result<(), String> {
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
    let mut held = Held {
        server: None,
        models: models.to_path_buf(),
        program: program.to_path_buf(),
        socket: socket.with_extension("model.sock"),
    };
    let mut last = Instant::now();
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false).ok();
                answer_one(stream, &mut held);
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
    drop(held);
    std::fs::remove_file(socket).ok();
    drop(lock);
    Ok(())
}

/// The model in memory, and where to find the others.
struct Held {
    server: Option<Server>,
    models: PathBuf,
    program: PathBuf,
    socket: PathBuf,
}

impl Held {
    /// The server for the question: the one running when it can do it, otherwise the
    /// model asked for, loaded in place of the other.
    #[cfg(unix)]
    fn server_for(&mut self, q: &Question, tell: &mut dyn FnMut(Reply)) -> Result<&Server, String> {
        if let Some(s) = &mut self.server
            && !s.alive()
        {
            self.server = None;
        }
        let keep = self.server.as_ref().is_some_and(|s| q.quick || s.model == q.model);
        if !keep {
            self.server = None;
            let m = crate::model::by_id(&q.model).ok_or_else(|| format!("No model is called {}.", q.model))?;
            let gguf = self.models.join(m.folder).join(m.file);
            if !gguf.is_file() {
                return Err(format!(
                    "{} is not on this computer: Settings › Tools › Daedalus AI.",
                    m.name
                ));
            }
            tell(Reply {
                loading: Some(m.name.into()),
                warning: short_of_memory(m),
                ..Reply::default()
            });
            let threads = crate::server::threads();
            self.server = Some(Server::start(&self.program, &gguf, m.id, &self.socket, threads)?);
        }
        self.server.as_ref().ok_or_else(|| "no model".to_string())
    }
}

/// When the computer has too little free memory for the model: then its pages are
/// read from the disk again and again, and an answer takes minutes.
fn short_of_memory(m: &crate::model::Model) -> Option<String> {
    let info = std::fs::read_to_string("/proc/meminfo").ok()?;
    let free = info
        .lines()
        .find_map(|l| l.strip_prefix("MemAvailable:"))?
        .split_whitespace()
        .next()?
        .parse::<u64>()
        .ok()?
        * 1024;
    let needs = m.size + 400_000_000;
    (free < needs).then(|| {
        format!(
            "Only {} MB of memory is free and {} needs about {} MB, so it will answer slowly. \
             Close other programs, or choose a smaller model.",
            free / 1_000_000,
            m.name,
            needs / 1_000_000
        )
    })
}

#[cfg(unix)]
fn answer_one(stream: std::os::unix::net::UnixStream, held: &mut Held) {
    let mut line = String::new();
    let Ok(mut out) = stream.try_clone() else { return };
    // A window sends its question at once; one that connects and says nothing (it
    // ended, or it is not a window) does not keep the others waiting.
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
    if BufReader::new(&stream).read_line(&mut line).is_err() {
        return;
    }
    stream.set_read_timeout(None).ok();
    let mut send = |r: &Reply| -> bool {
        serde_json::to_string(r).is_ok_and(|t| writeln!(out, "{t}").and_then(|_| out.flush()).is_ok())
    };
    let q = match serde_json::from_str::<Question>(&line) {
        Ok(q) => q,
        Err(e) => {
            send(&Reply {
                error: Some(format!("not a question: {e}")),
                ..Reply::default()
            });
            return;
        }
    };
    let mut told = Vec::new();
    let server = held.server_for(&q, &mut |r| told.push(r));
    for r in &told {
        send(r);
    }
    let server = match server {
        Ok(s) => s,
        Err(e) => {
            send(&Reply {
                error: Some(e),
                ..Reply::default()
            });
            return;
        }
    };
    send(&Reply {
        model: Some(server.model.clone()),
        ..Reply::default()
    });
    // Each piece goes to the window at once; a window that went away (closed, or the
    // user typed on) stops the answer.
    let r = server.chat(&q.messages, q.most, &mut |piece| {
        !window_left(&stream)
            && send(&Reply {
                piece: Some(piece.to_string()),
                ..Reply::default()
            })
    });
    match r {
        Ok(()) => send(&Reply {
            done: true,
            ..Reply::default()
        }),
        Err(e) => send(&Reply {
            error: Some(e),
            ..Reply::default()
        }),
    };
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_are_short_lines() {
        let r = Reply {
            piece: Some("é\n".into()),
            ..Reply::default()
        };
        let t = serde_json::to_string(&r).expect("writes");
        assert_eq!(t, r#"{"piece":"é\n","done":false}"#);
        assert!(!t.contains('\n'), "one line");
        let back: Reply = serde_json::from_str(r#"{"done":true}"#).expect("reads");
        assert!(back.done && back.piece.is_none());
    }
}
