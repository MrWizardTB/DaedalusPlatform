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

/// Set, with the scale beside it, when the IDE gave itself one scale for every monitor
/// (see `daedalus-ui`'s `scale`): the programs it starts do not inherit it.
pub const OWN_SCALE: &str = "DAEDALUS_OWN_X11_SCALE";

/// The variables the IDE set for itself, which its programs must not get.
fn own_variables() -> Vec<&'static str> {
    if std::env::var_os(OWN_SCALE).is_some() {
        vec![OWN_SCALE, "WINIT_X11_SCALE_FACTOR"]
    } else {
        Vec::new()
    }
}

/// Starts another window of this program, on its own: it outlives this one.
pub fn start_window(args: &[std::ffi::OsString]) -> Result<(), String> {
    start_detached(args, &[]).map_err(|e| format!("The new window did not start: {e}"))
}

/// Starts this program again, on its own (another window, a helper), with `args` and
/// these variables added: it outlives this one.
pub fn start_detached(args: &[std::ffi::OsString], vars: &[(&str, &str)]) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut c = Command::new(exe);
    c.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for (k, v) in vars {
        c.env(k, v);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        c.process_group(0);
    }
    let mut child = c.spawn().map_err(|e| e.to_string())?;
    // Waited for, so that one that ends while this one runs does not linger.
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// A program spoken to through its input and heard through its output and errors,
/// all three for the caller (curl, given what it sends on its input, not its command
/// line). It ends with the caller's [`kill_tree`] or by itself.
pub fn piped(program: &Path, args: &[std::ffi::OsString]) -> Result<std::process::Child, String> {
    let mut c = Command::new(program);
    c.args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for v in own_variables() {
        c.env_remove(v);
    }
    // Its own group, which kill_tree ends.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        c.process_group(0);
    }
    c.spawn().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            format!("{} is not installed.", program.display())
        } else {
            format!("{}: {e}", program.display())
        }
    })
}

/// A program that runs by itself, no input, its errors kept, for the caller to
/// follow and stop (a download).
pub fn quiet(program: &Path, args: &[std::ffi::OsString]) -> Result<std::process::Child, String> {
    let mut c = Command::new(program);
    c.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    for k in own_variables() {
        c.env_remove(k);
    }
    c.spawn()
        .map_err(|e| format!("{} did not start: {e}", program.display()))
}

/// A program that serves others for a while (a model's server): no input, its words
/// in `log`, in a process group of its own, so [`kill_tree`] ends it with all it
/// started. The caller keeps the child, waits for it and stops it.
pub fn background(program: &Path, args: &[std::ffi::OsString], log: &Path) -> Result<std::process::Child, String> {
    let file = std::fs::File::create(log).map_err(|e| format!("{}: {e}", log.display()))?;
    let err = file.try_clone().map_err(|e| e.to_string())?;
    let mut c = Command::new(program);
    c.args(args).stdin(Stdio::null()).stdout(file).stderr(err);
    for k in own_variables() {
        c.env_remove(k);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        c.process_group(0);
    }
    c.spawn()
        .map_err(|e| format!("{} did not start: {e}", program.display()))
}

/// Starts this program again in its place, with `vars` added: the same process,
/// arguments and folder. Returns only when that failed.
#[cfg(unix)]
pub fn restart_with(vars: &[(&str, String)]) -> std::io::Error {
    use std::os::unix::process::CommandExt;
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(e) => return e,
    };
    let mut c = Command::new(exe);
    c.args(std::env::args_os().skip(1));
    for (k, v) in vars {
        c.env(k, v);
    }
    c.exec()
}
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
    for k in own_variables() {
        c.env_remove(k);
    }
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

/// A system tool run to the end with the computer's own PATH, as for unpacking an
/// archive: its output, or why it failed.
pub fn tool(program: &str, args: &[&std::ffi::OsStr]) -> Result<String, String> {
    let out = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                format!("\"{program}\" is not installed.")
            } else {
                format!("{program}: {e}")
            }
        })?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(format!("{program}: {}", String::from_utf8_lossy(&out.stderr).trim()))
    }
}

/// Runs to the end, or stops it after `limit`. The error is what it printed.
pub fn output(env: &Env, launch: &Launch, dir: &Path, limit: Duration) -> Result<String, String> {
    output_of(env, launch, dir, None, limit)
}

/// The same, with a text it reads. Secrets go here, never into the arguments,
/// which every user of the computer can see.
pub fn output_of(
    env: &Env,
    launch: &Launch,
    dir: &Path,
    input: Option<String>,
    limit: Duration,
) -> Result<String, String> {
    let ran = outputs(env, launch, dir, input, limit)?;
    match ran {
        Ran { ok: true, out, .. } => Ok(out),
        Ran { out, err, .. } if err.trim().is_empty() => Err(out),
        Ran { err, .. } => Err(err),
    }
}

/// What a program wrote, on its output and its errors apart, and whether it ended well.
/// For programs whose exit code is an answer, not a failure (`npm outdated` ends with 1
/// when something is outdated, and may still write notices on its errors).
pub struct Ran {
    pub ok: bool,
    pub out: String,
    pub err: String,
}

/// Runs a program as [`output_of`] does, and keeps both of what it wrote whatever its
/// exit code. Err only when it did not start or could not be waited for.
pub fn outputs(env: &Env, launch: &Launch, dir: &Path, input: Option<String>, limit: Duration) -> Result<Ran, String> {
    let mut c = command(env, launch, dir);
    if input.is_some() {
        c.stdin(Stdio::piped());
    }
    let mut child = c
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{} did not start: {e}", launch.text()))?;
    let id = child.id();
    if let (Some(text), Some(mut stdin)) = (input, child.stdin.take()) {
        std::thread::spawn(move || stdin.write_all(text.as_bytes()));
    }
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
    status.map(|s| Ran {
        ok: s.success(),
        out,
        err,
    })
}

/// A program that is spoken to, one line for each message.
pub struct Talk {
    stdin: std::process::ChildStdin,
    id: u32,
}

pub enum TalkEvent {
    Line(String),
    /// Its last words.
    Ended(String),
}

impl Talk {
    pub fn start(
        env: &Env,
        launch: &Launch,
        dir: &Path,
        on: impl Fn(TalkEvent) + Send + 'static,
    ) -> Result<Self, String> {
        let mut child = command(env, launch, dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("{} did not start: {e}", launch.text()))?;
        let id = child.id();
        let (Some(stdin), Some(stdout), Some(mut stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err(format!("{} did not start", launch.text()));
        };
        let words = std::thread::spawn(move || {
            let mut s = Vec::new();
            stderr.read_to_end(&mut s).ok();
            String::from_utf8_lossy(&s).trim().to_string()
        });
        std::thread::spawn(move || {
            use std::io::BufRead;
            for l in std::io::BufReader::new(stdout).lines().map_while(Result::ok) {
                on(TalkEvent::Line(l));
            }
            child.wait().ok();
            on(TalkEvent::Ended(words.join().unwrap_or_default()));
        });
        Ok(Self { stdin, id })
    }

    /// `false` if it is gone.
    pub fn send(&mut self, line: &str) -> bool {
        writeln!(self.stdin, "{line}").and_then(|()| self.stdin.flush()).is_ok()
    }
}

impl Drop for Talk {
    fn drop(&mut self) {
        let id = self.id;
        std::thread::spawn(move || kill_tree(id));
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
        for k in own_variables() {
            c.env_remove(k);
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
    fn a_program_can_be_spoken_to() {
        let env = Env::new("test");
        let cat = Launch::new("/bin/cat", &[]);
        assert_eq!(
            output_of(&env, &cat, Path::new("/"), Some("a\nb".into()), Duration::from_secs(9)).as_deref(),
            Ok("a\nb")
        );
        let (tx, rx) = channel();
        let mut t = Talk::start(&env, &cat, Path::new("/"), move |e| {
            tx.send(e).ok();
        })
        .expect("starts");
        assert!(t.send("hello"));
        let first = rx.recv_timeout(Duration::from_secs(9)).expect("answers");
        assert!(matches!(first, TalkEvent::Line(l) if l == "hello"));
        drop(t);
        let last = rx.recv_timeout(Duration::from_secs(9)).expect("ends");
        assert!(matches!(last, TalkEvent::Ended(_)));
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

/// Opens a file or folder with the program the system has for it: a folder in the
/// file manager.
pub fn open_with_system(path: &Path) -> Result<(), String> {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    let mut child = Command::new(opener)
        .arg(path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("{opener}: {e}"))?;
    // Waited for, so that it does not stay behind as a dead process.
    std::thread::spawn(move || child.wait());
    Ok(())
}
