//! Child processes. A program in the Run window or the terminal gets a real
//! terminal, so it prints colours and progress as it would anywhere else.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};

use crate::env::Env;
use crate::ext::Launch;

/// A quiet command: no window, no input, the IDE's PATH.
pub fn command(env: &Env, launch: &Launch, dir: &Path) -> Command {
    let mut c = Command::new(&launch.program);
    c.args(&launch.args)
        .current_dir(if launch.dir.as_os_str().is_empty() {
            dir
        } else {
            &launch.dir
        })
        .env("PATH", env.path_var())
        .envs(launch.env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        c.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(NO_WINDOW);
    }
    c
}

/// Runs to the end, or stops it after `limit`. The error is what it printed.
pub fn output(env: &Env, launch: &Launch, dir: &Path, limit: Duration) -> Result<String, String> {
    let mut child = command(env, launch, dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{} did not start: {e}", launch.text()))?;
    let id = child.id();
    let done = Arc::new(Mutex::new(false));
    let timer = done.clone();
    std::thread::spawn(move || {
        let until = Instant::now() + limit;
        while Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
            if timer.lock().is_ok_and(|d| *d) {
                return;
            }
        }
        kill_tree(id);
    });
    let mut err = child.stderr.take();
    let errors = std::thread::spawn(move || {
        let mut s = Vec::new();
        if let Some(e) = err.as_mut() {
            e.read_to_end(&mut s).ok();
        }
        String::from_utf8_lossy(&s).into_owned()
    });
    let mut out = Vec::new();
    if let Some(mut o) = child.stdout.take() {
        o.read_to_end(&mut out).ok();
    }
    let status = child.wait().map_err(|e| e.to_string());
    if let Ok(mut d) = done.lock() {
        *d = true;
    }
    let out = String::from_utf8_lossy(&out).into_owned();
    let err = errors.join().unwrap_or_default();
    match status {
        Ok(s) if s.success() => Ok(out),
        Ok(_) if err.trim().is_empty() => Err(out),
        Ok(_) => Err(err),
        Err(e) => Err(e),
    }
}

/// Ends a process and everything it started.
pub fn kill_tree(id: u32) {
    let run = |program: &str, args: &[&str]| {
        Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .ok();
    };
    if cfg!(windows) {
        run("taskkill", &["/T", "/F", "/PID", &id.to_string()]);
    } else {
        let group = format!("-{id}");
        run("kill", &["-TERM", "--", &group]);
        std::thread::sleep(Duration::from_millis(250));
        run("kill", &["-KILL", "--", &group]);
    }
}

pub enum PtyEvent {
    Output(Vec<u8>),
    Ended(Option<u32>),
}

/// A program with a terminal of its own.
pub struct Pty {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    killer: Box<dyn ChildKiller + Send + Sync>,
    id: Option<u32>,
    ended: Arc<AtomicBool>,
}

impl Pty {
    pub fn start(
        env: &Env,
        launch: &Launch,
        dir: &Path,
        (cols, rows): (u16, u16),
        on: impl Fn(PtyEvent) + Send + 'static,
    ) -> Result<Self, String> {
        let size = PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        };
        let pair = native_pty_system().openpty(size).map_err(|e| e.to_string())?;
        let mut c = CommandBuilder::new(&launch.program);
        c.args(&launch.args);
        c.cwd(if launch.dir.as_os_str().is_empty() {
            dir
        } else {
            &launch.dir
        });
        let base: [(&str, OsString); 4] = [
            ("PATH", env.path_var()),
            ("TERM", "xterm-256color".into()),
            ("COLORTERM", "truecolor".into()),
            ("TERM_PROGRAM", "Daedalus".into()),
        ];
        for (k, v) in base {
            c.env(k, v);
        }
        for (k, v) in &launch.env {
            c.env(k, v);
        }
        let mut child = pair
            .slave
            .spawn_command(c)
            .map_err(|e| format!("{} did not start: {e}", launch.text()))?;
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
        let writer = pair.master.take_writer().map_err(|e| e.to_string())?;
        let killer = child.clone_killer();
        let id = child.process_id();
        let ended = Arc::new(AtomicBool::new(false));
        let end = ended.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 16 * 1024];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => on(PtyEvent::Output(buf[..n].to_vec())),
                }
            }
            let code = child.wait().ok().map(|s| s.exit_code());
            end.store(true, Ordering::Release);
            on(PtyEvent::Ended(code));
        });
        Ok(Self {
            master: pair.master,
            writer,
            killer,
            id,
            ended,
        })
    }

    pub fn write(&mut self, bytes: &[u8]) {
        self.writer.write_all(bytes).ok();
        self.writer.flush().ok();
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        self.master
            .resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .ok();
    }

    pub fn stop(&mut self) {
        match self.id {
            Some(id) => {
                std::thread::spawn(move || kill_tree(id));
            }
            None => {
                self.killer.kill().ok();
            }
        }
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        if let Some(id) = self.id
            && !self.ended.load(Ordering::Acquire)
        {
            // Waits: the app may be closing, and nothing may be left behind.
            kill_tree(id);
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn a_program_gets_a_terminal_and_its_exit_code_is_known() {
        let env = Env::new("test");
        let (tx, rx) = channel();
        let sh = Launch::new("/bin/sh", &["-c", "test -t 1 && printf yes; exit 3"]);
        let _p = Pty::start(&env, &sh, Path::new("/"), (80, 24), move |e| {
            tx.send(e).ok();
        })
        .expect("sh starts");
        let mut out = Vec::new();
        loop {
            match rx.recv_timeout(Duration::from_secs(10)).expect("an event") {
                PtyEvent::Output(o) => out.extend(o),
                PtyEvent::Ended(code) => {
                    assert_eq!(code, Some(3));
                    break;
                }
            }
        }
        assert_eq!(String::from_utf8_lossy(&out), "yes");
    }

    #[test]
    fn a_command_that_hangs_is_stopped_with_its_children() {
        let env = Env::new("test");
        let sh = Launch::new("/bin/sh", &["-c", "sleep 30 & wait"]);
        let start = Instant::now();
        assert!(output(&env, &sh, Path::new("/"), Duration::from_millis(200)).is_err());
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}
