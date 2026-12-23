//! llama.cpp's server, holding one model, spoken to over a local socket that only this
//! user can open: no network port. The helper starts it, asks it, and stops it.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Child;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// One turn of a conversation, as the model reads it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Message {
    /// "system", "user" or "assistant".
    pub role: String,
    pub content: String,
}

impl Message {
    pub fn new(role: &str, content: impl Into<String>) -> Self {
        Self {
            role: role.into(),
            content: content.into(),
        }
    }
}

/// The context the server keeps: questions and answers together fit in it.
pub const CONTEXT: usize = 4096;

pub struct Server {
    child: Child,
    socket: PathBuf,
    pub model: String,
}

impl Server {
    /// Starts the server for the model at `gguf` and waits until it has loaded it.
    /// `watch`: the helper's process id. A small shell beside the server ends the
    /// server when the helper is gone, however it ended, so no model is left in memory.
    #[cfg(unix)]
    pub fn start(program: &Path, gguf: &Path, model: &str, socket: &Path, threads: usize) -> Result<Self, String> {
        std::fs::remove_file(socket).ok();
        let watch = std::process::id().to_string();
        let script = r#"p=$1; shift; "$@" & s=$!
while kill -0 "$s" 2>/dev/null && kill -0 "$p" 2>/dev/null; do sleep 1; done
kill "$s" 2>/dev/null; wait "$s""#;
        let mut args: Vec<std::ffi::OsString> = vec!["-c".into(), script.into(), "sh".into(), watch.into()];
        args.push(program.into());
        for a in [
            "--model".into(),
            gguf.as_os_str().to_owned(),
            "--host".into(),
            socket.as_os_str().to_owned(),
            "--threads".into(),
            threads.to_string().into(),
            "--ctx-size".into(),
            CONTEXT.to_string().into(),
            // One question at a time; no cache of old prompts in memory beyond the one slot.
            "--parallel".into(),
            "1".into(),
            "--cache-ram".into(),
            "0".into(),
            "--no-webui".into(),
        ] {
            args.push(a);
        }
        let log = socket.with_extension("log");
        let child = daedalus_platform::process::background(Path::new("/bin/sh"), &args, &log)?;
        let mut s = Server {
            child,
            socket: socket.to_path_buf(),
            model: model.to_string(),
        };
        let started = Instant::now();
        loop {
            if let Ok(Some(_)) = s.child.try_wait() {
                let said = std::fs::read_to_string(&log).unwrap_or_default();
                let last = said.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("");
                return Err(format!("The model's server ended: {last}"));
            }
            if s.healthy() {
                return Ok(s);
            }
            if started.elapsed() > Duration::from_secs(120) {
                return Err("The model took too long to load.".into());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    #[cfg(unix)]
    fn healthy(&self) -> bool {
        let Ok(mut c) = std::os::unix::net::UnixStream::connect(&self.socket) else {
            return false;
        };
        c.set_read_timeout(Some(Duration::from_secs(2))).ok();
        if c.write_all(b"GET /health HTTP/1.1\r\nHost: daedalus\r\nConnection: close\r\n\r\n")
            .is_err()
        {
            return false;
        }
        let mut first = String::new();
        BufReader::new(c).read_line(&mut first).is_ok() && first.contains(" 200 ")
    }

    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Asks the model and gives each piece of the answer to `piece` as it comes;
    /// `piece` answering `false` stops it (the server stops when the socket closes).
    #[cfg(unix)]
    pub fn chat(&self, messages: &[Message], most: usize, piece: &mut dyn FnMut(&str) -> bool) -> Result<(), String> {
        let body = serde_json::json!({
            "messages": messages,
            "max_tokens": most,
            "stream": true,
            // The front of the conversation stays the same from turn to turn, so the
            // server reads only what is new.
            "cache_prompt": true,
            "temperature": 0.2,
            "top_p": 0.9,
        })
        .to_string();
        let mut c =
            std::os::unix::net::UnixStream::connect(&self.socket).map_err(|e| format!("The model's server: {e}"))?;
        let head = format!(
            "POST /v1/chat/completions HTTP/1.1\r\nHost: daedalus\r\nContent-Type: application/json\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        c.write_all(head.as_bytes())
            .and_then(|_| c.write_all(body.as_bytes()))
            .map_err(|e| e.to_string())?;
        // Reading a long question can take a while before the first piece.
        c.set_read_timeout(Some(Duration::from_secs(180))).ok();
        let mut r = BufReader::new(c.try_clone().map_err(|e| e.to_string())?);
        let mut status = String::new();
        r.read_line(&mut status).map_err(|e| e.to_string())?;
        let mut chunked = false;
        loop {
            let mut h = String::new();
            r.read_line(&mut h).map_err(|e| e.to_string())?;
            if h.trim().is_empty() {
                break;
            }
            let lower = h.to_ascii_lowercase();
            if lower.starts_with("transfer-encoding:") && lower.contains("chunked") {
                chunked = true;
            }
        }
        let body: Box<dyn Read> = if chunked {
            Box::new(Chunked::new(r))
        } else {
            Box::new(r)
        };
        if !status.contains(" 200 ") {
            let mut said = String::new();
            BufReader::new(body).take(4000).read_to_string(&mut said).ok();
            return Err(error_of(&said).unwrap_or_else(|| status.trim().to_string()));
        }
        let mut lines = BufReader::new(body);
        let mut line = Vec::new();
        loop {
            line.clear();
            let n = lines.read_until(b'\n', &mut line).map_err(|e| e.to_string())?;
            if n == 0 {
                return Ok(());
            }
            match event(&String::from_utf8_lossy(&line)) {
                Event::Piece(t) => {
                    if !piece(&t) {
                        c.shutdown(std::net::Shutdown::Both).ok();
                        return Ok(());
                    }
                }
                Event::Done => return Ok(()),
                Event::Error(e) => return Err(e),
                Event::Nothing => {}
            }
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        daedalus_platform::process::kill_tree(self.child.id());
        self.child.wait().ok();
        std::fs::remove_file(&self.socket).ok();
    }
}

/// What one line of the server's event stream says.
#[derive(Debug, PartialEq)]
enum Event {
    Piece(String),
    Done,
    Error(String),
    Nothing,
}

/// One line of the event stream.
fn event(line: &str) -> Event {
    let Some(data) = line.trim_end().strip_prefix("data:") else {
        return Event::Nothing;
    };
    let data = data.trim();
    if data == "[DONE]" {
        return Event::Done;
    }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(data) else {
        return Event::Nothing;
    };
    if let Some(e) = error_of(data) {
        return Event::Error(e);
    }
    match v["choices"][0]["delta"]["content"].as_str() {
        Some(t) if !t.is_empty() => Event::Piece(t.to_string()),
        _ => Event::Nothing,
    }
}

fn error_of(said: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(said.trim()).ok()?;
    v["error"]["message"].as_str().map(str::to_string)
}

/// The body of an answer sent in chunks (HTTP/1.1), read as one stream.
struct Chunked<R> {
    inner: R,
    left: usize,
    done: bool,
}

impl<R: BufRead> Chunked<R> {
    fn new(inner: R) -> Self {
        Self {
            inner,
            left: 0,
            done: false,
        }
    }
}

impl<R: BufRead> Read for Chunked<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.done || buf.is_empty() {
            return Ok(0);
        }
        if self.left == 0 {
            let mut size = String::new();
            // The line ending the chunk before, then the size of this one.
            loop {
                size.clear();
                if self.inner.read_line(&mut size)? == 0 {
                    self.done = true;
                    return Ok(0);
                }
                if !size.trim().is_empty() {
                    break;
                }
            }
            let hex = size.trim().split(';').next().unwrap_or("0");
            self.left = usize::from_str_radix(hex, 16)
                .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "bad chunk"))?;
            if self.left == 0 {
                self.done = true;
                return Ok(0);
            }
        }
        let most = buf.len().min(self.left);
        let n = self.inner.read(&mut buf[..most])?;
        if n == 0 {
            self.done = true;
        }
        self.left -= n;
        Ok(n)
    }
}

/// Threads for the model: two leave the rest of the computer free while typing. Four
/// were measured only about 15% faster on a four-thread laptop.
pub fn threads() -> usize {
    std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).clamp(2, 4))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stream_is_read_piece_by_piece() {
        assert_eq!(
            event(r#"data: {"choices":[{"delta":{"content":"Hel"}}]}"#),
            Event::Piece("Hel".into())
        );
        assert_eq!(
            event(r#"data: {"choices":[{"delta":{"role":"assistant"}}]}"#),
            Event::Nothing
        );
        assert_eq!(event(": keep-alive"), Event::Nothing);
        assert_eq!(event("data: [DONE]\r\n"), Event::Done);
        assert_eq!(
            event(r#"data: {"error":{"code":400,"message":"the request exceeds the context"}}"#),
            Event::Error("the request exceeds the context".into())
        );
    }

    #[test]
    fn chunks_are_put_together() {
        // A piece of a letter of two bytes split across chunks stays whole.
        let raw = "5\r\ndata:\r\n4\r\n é\n\r\n0\r\n\r\n";
        let mut out = String::new();
        Chunked::new(BufReader::new(raw.as_bytes()))
            .read_to_string(&mut out)
            .expect("reads");
        assert_eq!(out, "data: é\n");
    }
}
