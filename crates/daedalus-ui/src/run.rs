//! Run configurations, and the programs started from them.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use daedalus_platform::ext::{Debugger, Launch, RunConfig};
use daedalus_platform::project;

use crate::console::Console;
use crate::ide::{Ide, Tone};

pub struct Run {
    pub console: Console,
    pub config: RunConfig,
    pub debug: bool,
    /// Ended because the user wanted it.
    pub stopped: bool,
}

#[derive(Default)]
pub struct Runs {
    pub configs: Vec<RunConfig>,
    /// The name of the chosen one.
    pub selected: String,
    pub list: Vec<Run>,
    pub active: usize,
    pub shells: Vec<Console>,
    pub shell: usize,
    next: u64,
}

impl Runs {
    pub fn set_configs(&mut self, configs: Vec<RunConfig>) {
        self.configs = configs;
        if !self.configs.iter().any(|c| c.name == self.selected) {
            self.selected = self.configs.first().map(|c| c.name.clone()).unwrap_or_default();
        }
    }

    pub fn current(&self) -> Option<&RunConfig> {
        self.configs.iter().find(|c| c.name == self.selected)
    }

    pub fn is_running(&self, name: &str) -> bool {
        self.list.iter().any(|r| r.config.name == name && r.console.running())
    }

    pub fn any(&self) -> bool {
        self.list.iter().any(|r| r.console.running())
    }

    pub fn stop(&mut self, name: &str) {
        for r in self.list.iter_mut().filter(|r| r.config.name == name) {
            r.stopped = true;
            r.console.stop();
        }
    }

    pub fn stop_all(&mut self) {
        // Dropping a console ends what runs in it.
        self.list.clear();
        self.shells.clear();
        self.configs.clear();
        self.selected.clear();
        self.active = 0;
        self.shell = 0;
    }

    /// A configuration that would run this file.
    pub fn for_file(&self, path: &Path, ide: &Ide) -> Option<RunConfig> {
        let p = ide.project.as_ref()?;
        ide.registry.run_types.iter().find_map(|t| t.for_file(p, path))
    }

    fn id(&mut self) -> u64 {
        self.next += 1;
        self.next
    }
}

pub fn can_debug(ide: &Ide, c: &RunConfig) -> bool {
    ide.registry.run_type(&c.kind).is_some_and(|t| t.debugs())
}

/// Starts the chosen configuration.
pub fn start_selected(ide: &mut Ide, debug: bool) {
    match ide.runs.current().cloned() {
        Some(c) => start(ide, c, debug),
        None => ide.run_action("edit-runs"),
    }
}

/// Starts a configuration that is not in the list, and puts it there.
pub fn start_temporary(ide: &mut Ide, mut c: RunConfig, debug: bool) {
    c.found = true;
    ide.runs.selected.clone_from(&c.name);
    if !ide.runs.configs.iter().any(|o| o.name == c.name) {
        ide.runs.configs.push(c.clone());
    }
    start(ide, c, debug);
}

pub fn start(ide: &mut Ide, c: RunConfig, debug: bool) {
    let Some(project) = ide.project.clone() else { return };
    if !ide.trusted {
        ide.dialogs.push(Box::new(crate::dialogs::Trust));
        return;
    }
    if ide.settings.autosave {
        ide.save_all();
    }
    let registry = ide.registry.clone();
    let Some(kind) = registry.run_type(&c.kind) else {
        ide.note(
            Tone::Error,
            "It cannot be run",
            &format!("No plugin knows the kind \"{}\".", c.kind),
        );
        return;
    };
    let mut debugger = None;
    let launch = if debug {
        match kind.debug(&c, &project, &ide.env) {
            Some(Ok(d)) => {
                debugger = Some(d.debugger);
                Ok(d.launch)
            }
            Some(Err(e)) => Err(e),
            None => Err("This kind of configuration cannot be debugged.".into()),
        }
    } else {
        kind.launch(&c, &project, &ide.env)
    };
    let mut launch: Launch = match launch {
        Ok(l) => l,
        Err(why) => {
            ide.note(Tone::Error, &format!("'{}' did not start", c.name), &why);
            return;
        }
    };
    launch.env.extend(c.env.iter().cloned());
    if !c.dir.is_empty() {
        launch.dir = project.root.join(&c.dir);
    }
    begin(ide, c, &launch, debugger);
}

/// Runs a command of a plugin, with its output in the Run window.
pub fn start_launch(ide: &mut Ide, c: RunConfig, launch: Launch) {
    ide.save_all();
    begin(ide, c, &launch, None);
}

fn begin(ide: &mut Ide, c: RunConfig, launch: &Launch, debugger: Option<Arc<dyn Debugger>>) {
    let Some(root) = ide.project.as_ref().map(|p| p.root.clone()) else {
        return;
    };
    let debug = debugger.is_some();
    let id = ide.runs.id();
    // Tests whose results a plugin reads show them in the Tests window.
    let tests = !debug
        && ide
            .registry
            .run_type(&c.kind)
            .zip(ide.project.as_ref())
            .is_some_and(|(k, p)| k.tests(&c, p));
    if tests {
        crate::tests::began(ide, &c, id);
    }
    let mut console = Console::start(id, &c.name, &ide.env, launch, &root, &ide.ctx);
    console.screen.print(&format!("\x1b[2m{}\x1b[0m\n", launch.text()));
    if let Some(d) = debugger {
        crate::debug::begin(ide, &mut console, d);
    }
    let run = Run {
        console,
        config: c,
        debug,
        stopped: false,
    };
    // The same configuration again uses its tab again.
    match ide.runs.list.iter().position(|r| r.config.name == run.config.name) {
        Some(i) => {
            ide.runs.list[i] = run;
            ide.runs.active = i;
        }
        None => {
            ide.runs.list.push(run);
            ide.runs.active = ide.runs.list.len() - 1;
        }
    }
    ide.show_window(if debug {
        "debug"
    } else if tests {
        "tests"
    } else {
        "run"
    });
}

pub fn close(ide: &mut Ide, i: usize) {
    if i < ide.runs.list.len() {
        ide.runs.list.remove(i);
        ide.runs.active = ide.runs.active.min(ide.runs.list.len().saturating_sub(1));
        if ide.runs.list.is_empty() && ide.layout.bottom == "run" {
            ide.layout.bottom = "";
        }
    }
}

/// The user's shell in a new tab of the terminal.
pub fn new_shell(ide: &mut Ide, dir: Option<PathBuf>) {
    let Some(root) = ide.project.as_ref().map(|p| p.root.clone()) else {
        return;
    };
    let shell = if !ide.settings.shell.is_empty() {
        ide.settings.shell.clone()
    } else if cfg!(windows) {
        "powershell.exe".into()
    } else {
        std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into())
    };
    let id = ide.runs.id();
    let n = ide.runs.shells.len() + 1;
    let title = if n == 1 {
        "Local".to_string()
    } else {
        format!("Local ({n})")
    };
    let launch = Launch::new(shell, if cfg!(windows) { &[] } else { &["-l"] });
    let c = Console::start(id, &title, &ide.env, &launch, &dir.unwrap_or(root), &ide.ctx);
    ide.runs.shells.push(c);
    ide.runs.shell = ide.runs.shells.len() - 1;
}

/// Runs a generator in its own Terminal tab, in the project's new folder. The tab
/// stays when it ends; then Git, if it was asked for and a project was made.
/// Runs a program in the Terminal, in `dir`. With `git_when`, Git starts in `dir` as
/// soon as that file is there (the generator made the project).
pub fn generate(ide: &mut Ide, title: &str, launch: &Launch, dir: &Path, git_when: Option<&str>) {
    start_in_terminal(ide, title, launch, dir, git_when, true);
}

/// The lines of [`script`], in the Terminal: each shows itself as it runs.
pub fn run_script(ide: &mut Ide, title: &str, sh: &Path, lines: &str, dir: &Path, git_when: Option<&str>) {
    let launch = Launch::new(sh, &["-c", lines]);
    start_in_terminal(ide, title, &launch, dir, git_when, false);
}

fn start_in_terminal(ide: &mut Ide, title: &str, launch: &Launch, dir: &Path, git_when: Option<&str>, show: bool) {
    let id = ide.runs.id();
    let mut c = Console::start(id, title, &ide.env, launch, dir, &ide.ctx);
    c.keep = true;
    c.then_git = git_when.map(|f| (dir.to_path_buf(), f.to_string()));
    if show {
        c.screen.print(&format!("\x1b[2m{}\x1b[0m\n", launch.text()));
    }
    ide.runs.shells.push(c);
    ide.runs.shell = ide.runs.shells.len() - 1;
    ide.show_window("terminal");
    ide.layout.focus = "terminal";
}

/// A shell script that runs the lines in order, each shown before it runs, and stops
/// at the first that fails, saying so. Empty lines and lines starting with # are
/// left out.
pub fn script(lines: &str) -> String {
    let mut out = String::new();
    for line in lines
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        let shown = line.replace('\'', "'\\''");
        out.push_str(&format!("printf '\\033[2m$ %s\\033[0m\\n' '{shown}'\n"));
        out.push_str(&format!(
            "{line}\ns=$?; if [ $s -ne 0 ]; then printf '\\033[31mStopped: exit code %s\\033[0m\\n' \"$s\"; exit $s; fi\n"
        ));
    }
    out
}

pub fn tick(ide: &mut Ide) {
    let mut ended = Vec::new();
    for r in &mut ide.runs.list {
        if r.console.tick() {
            let code = r.console.ended.flatten();
            let how = match code {
                Some(0) => "\n\x1b[2mFinished with exit code 0\x1b[0m\n".to_string(),
                _ if r.stopped => "\n\x1b[2mStopped\x1b[0m\n".to_string(),
                Some(c) => format!("\n\x1b[31mFinished with exit code {c}\x1b[0m\n"),
                None => "\n\x1b[31mEnded\x1b[0m\n".to_string(),
            };
            r.console.screen.print(&how);
            ended.push((r.console.id, r.config.name.clone(), code, r.stopped));
        }
    }
    let mut files = false;
    for (id, name, code, stopped) in ended {
        files = true;
        crate::debug::ended(ide, id);
        // Tests say how they ended in their own window.
        let tested = crate::tests::ended(ide, id, stopped);
        let seen = ide.layout.bottom == "run" || ide.layout.bottom == "debug";
        if !tested && !seen && !stopped && code != Some(0) {
            ide.note(
                Tone::Error,
                &format!("'{name}' failed"),
                &format!("Exit code {}", code.map_or("unknown".into(), |c| c.to_string())),
            );
        }
    }
    // A shell that ended closes its tab; a generator's stays, and says how it ended.
    let before = ide.runs.shells.len();
    let mut made = Vec::new();
    ide.runs.shells.retain_mut(|c| {
        // Git as soon as the generator has made a project, not only when it ends: it may
        // go on to install and start a server that runs until it is stopped. Git only
        // adds its own folder, so the files still being written do not matter.
        if c.then_git.as_ref().is_some_and(|(d, f)| d.join(f).exists()) {
            made.extend(c.then_git.take());
        }
        if !c.tick() {
            return true;
        }
        if !c.keep {
            return false;
        }
        let how = match c.ended.flatten() {
            Some(0) => "\n\x1b[2mFinished with exit code 0\x1b[0m\n".to_string(),
            Some(n) => format!("\n\x1b[31mFinished with exit code {n}\x1b[0m\n"),
            None => "\n\x1b[2mEnded\x1b[0m\n".to_string(),
        };
        c.screen.print(&how);
        made.extend(c.then_git.take());
        true
    });
    for (dir, file) in made {
        // Only where it made a project: a generator that stopped at its first
        // question leaves the folder as it was.
        if dir.join(file).exists() && !dir.join(".git").exists() {
            let env = ide.env.clone();
            daedalus_platform::git::run(&env, &dir, &["init", "-b", "main"]).ok();
        }
        files = true;
    }
    if ide.runs.shells.len() != before {
        ide.runs.shell = ide.runs.shell.min(ide.runs.shells.len().saturating_sub(1));
        if ide.runs.shells.is_empty() && ide.layout.bottom == "terminal" {
            ide.layout.bottom = "";
        }
    }
    if files {
        // It may have made files, or taken some away.
        ide.reload_changed();
        ide.files_changed();
    }
}

/// Watches the project's top folders while programs run or the window is
/// used, so files made elsewhere show up.
pub fn watch(ide: &Ide) {
    let Some(p) = ide.project.clone() else { return };
    let dirs: Vec<PathBuf> = ide
        .expanded
        .iter()
        .filter(|d| d.starts_with(&p.root))
        .cloned()
        .collect();
    let post = ide.jobs.post();
    std::thread::spawn(move || {
        let state = |dirs: &[PathBuf]| dirs.iter().map(|d| project::modified(d)).collect::<Vec<_>>();
        let first = state(&dirs);
        std::thread::sleep(Duration::from_secs(2));
        let changed = state(&dirs) != first;
        post.send(move |ide| {
            if ide.project.as_ref() == Some(&p) {
                ide.reload_changed();
                if changed {
                    ide.files_changed();
                }
            }
            ide.watching = false;
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_run_in_order_and_stop_at_a_failure() {
        let s = script("echo 'one'\n\n# a note\nfalse\necho three");
        let out = std::process::Command::new("sh")
            .args(["-c", &s])
            .output()
            .expect("sh runs");
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains("$ echo 'one'") && text.contains("\none\n"), "{text}");
        assert!(text.contains("Stopped: exit code 1"), "{text}");
        assert!(!text.contains("three"), "{text}");
        assert_eq!(out.status.code(), Some(1));
    }
}
