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
    /// Saved, found and temporary configurations, in that order.
    pub configs: Vec<RunConfig>,
    /// The name of the chosen one.
    pub selected: String,
    /// Made to run one file or test, kept until the IDE closes or they are saved.
    pub temporary: Vec<RunConfig>,
    /// Why the saved configurations could not be read.
    pub problem: Option<String>,
    pub list: Vec<Run>,
    pub active: usize,
    pub shells: Vec<Console>,
    pub shell: usize,
    /// Starts that wait: for configurations to run first, or for the run they
    /// replace to end.
    pub waiting: Vec<Waiting>,
    next: u64,
}

/// A start that waits for something.
pub struct Waiting {
    pub config: RunConfig,
    pub debug: bool,
    /// The run that has to end first, and whether it has to succeed.
    pub after: Option<(u64, bool)>,
    /// Configurations, by name, still to run first, in order.
    pub first: Vec<String>,
    /// The run whose tab it takes, when it replaces one.
    pub tab: Option<u64>,
}

/// `selected` when the choice is the file in the editor, not a configuration.
pub const CURRENT_FILE: &str = "\u{1}current file";

/// More temporary configurations than this push out the oldest.
const TEMPORARY: usize = 5;

impl Runs {
    pub fn set_configs(&mut self, mut configs: Vec<RunConfig>) {
        self.temporary
            .retain(|t| !configs.iter().any(|c| c.name == t.name || c.same_as(t)));
        configs.extend(self.temporary.iter().cloned());
        self.configs = configs;
        if self.selected != CURRENT_FILE && !self.configs.iter().any(|c| c.name == self.selected) {
            self.selected = self.configs.first().map(|c| c.name.clone()).unwrap_or_default();
        }
    }

    pub fn current(&self) -> Option<&RunConfig> {
        self.configs.iter().find(|c| c.name == self.selected)
    }

    pub fn is_running(&self, name: &str) -> bool {
        self.list.iter().any(|r| r.config.name == name && r.console.running())
            || self.waiting.iter().any(|w| w.config.name == name)
    }

    pub fn any(&self) -> bool {
        self.list.iter().any(|r| r.console.running()) || !self.waiting.is_empty()
    }

    /// Stops every run of this configuration, and what waits to start it.
    pub fn stop(&mut self, name: &str) {
        self.waiting.retain(|w| w.config.name != name);
        for r in self.list.iter_mut().filter(|r| r.config.name == name) {
            r.stopped = true;
            r.console.stop();
        }
    }

    /// Stops one run.
    pub fn stop_run(&mut self, id: u64) {
        self.waiting.retain(|w| w.tab != Some(id));
        if let Some(r) = self.list.iter_mut().find(|r| r.console.id == id) {
            r.stopped = true;
            r.console.stop();
        }
    }

    pub fn stop_all(&mut self) {
        // Dropping a console ends what runs in it.
        self.list.clear();
        self.shells.clear();
        self.configs.clear();
        self.temporary.clear();
        self.waiting.clear();
        self.problem = None;
        self.selected.clear();
        self.active = 0;
        self.shell = 0;
    }

    /// A configuration that would run this file.
    pub fn for_file(&self, path: &Path, ide: &Ide) -> Option<RunConfig> {
        let p = ide.project.as_ref()?;
        ide.registry.run_types.iter().find_map(|t| t.for_file(p, path))
    }

    /// Keeps a temporary configuration, the newest last.
    pub fn add_temporary(&mut self, mut c: RunConfig) -> RunConfig {
        c.found = false;
        c.temporary = true;
        if let Some(same) = self.configs.iter().find(|o| o.same_as(&c) && !o.temporary) {
            // It is saved, or found, already: run that one.
            return same.clone();
        }
        self.temporary.retain(|t| !t.same_as(&c) && t.name != c.name);
        // Another configuration may have its name.
        let base = c.name.clone();
        let mut n = 2;
        while self.configs.iter().any(|o| o.name == c.name && !o.temporary) {
            c.name = format!("{base} ({n})");
            n += 1;
        }
        self.temporary.push(c.clone());
        while self.temporary.len() > TEMPORARY {
            let old = self.temporary.remove(0);
            self.configs.retain(|o| o.name != old.name || !o.temporary);
        }
        self.configs
            .retain(|o| !(o.temporary && !self.temporary.iter().any(|t| t.name == o.name)));
        if let Some(i) = self.configs.iter().position(|o| o.temporary && o.name == c.name) {
            self.configs[i] = c.clone();
        } else {
            self.configs.push(c.clone());
        }
        c
    }

    fn id(&mut self) -> u64 {
        self.next += 1;
        self.next
    }
}

pub fn can_debug(ide: &Ide, c: &RunConfig) -> bool {
    ide.registry.run_type(&c.kind).is_some_and(|t| t.debugs())
}

/// Starts the chosen configuration, or what runs the file in the editor.
pub fn start_selected(ide: &mut Ide, debug: bool) {
    if ide.runs.selected == CURRENT_FILE {
        match current_file(ide) {
            Some(c) => {
                let c = ide.runs.add_temporary(c);
                start(ide, c, debug);
            }
            None => ide.note(
                Tone::Info,
                "This file cannot be run",
                "Open a file that can run, or choose a configuration.",
            ),
        }
        return;
    }
    match ide.runs.current().cloned() {
        Some(c) => start(ide, c, debug),
        None => ide.run_action("edit-runs"),
    }
}

/// What runs the file in the editor.
pub fn current_file(ide: &Ide) -> Option<RunConfig> {
    ide.active_path().and_then(|p| ide.runs.for_file(&p, ide))
}

/// The configuration the Run button starts now.
pub fn chosen(ide: &Ide) -> Option<RunConfig> {
    if ide.runs.selected == CURRENT_FILE {
        current_file(ide)
    } else {
        ide.runs.current().cloned()
    }
}

/// Starts a configuration made for one file or test, and keeps it as a temporary one.
pub fn start_temporary(ide: &mut Ide, c: RunConfig, debug: bool) {
    let c = ide.runs.add_temporary(c);
    ide.runs.selected.clone_from(&c.name);
    start(ide, c, debug);
}

/// The configurations to run before `c`, the deepest first, each once.
fn before(all: &[RunConfig], c: &RunConfig) -> Result<Vec<String>, String> {
    fn walk(all: &[RunConfig], c: &RunConfig, path: &mut Vec<String>, out: &mut Vec<String>) -> Result<(), String> {
        for name in &c.before {
            if path.contains(name) {
                return Err(format!("'{name}' would run before itself."));
            }
            let b = all
                .iter()
                .find(|o| &o.name == name)
                .ok_or_else(|| format!("'{}' runs '{name}' first, which no longer exists.", c.name))?;
            path.push(name.clone());
            walk(all, b, path, out)?;
            path.pop();
            if !out.contains(name) {
                out.push(name.clone());
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(all, c, &mut vec![c.name.clone()], &mut out)?;
    Ok(out)
}

/// Starts a configuration: first those it runs before launch, and, unless it may run
/// more than once, after the run of it that goes on has stopped.
pub fn start(ide: &mut Ide, c: RunConfig, debug: bool) {
    if ide.project.is_none() {
        return;
    }
    if !ide.trusted {
        ide.dialogs.push(Box::new(crate::dialogs::Trust));
        return;
    }
    if let Some(why) = c.problem(&ide.runs.configs) {
        ide.note(Tone::Error, &format!("'{}' did not start", c.name), &why);
        return;
    }
    let first = match before(&ide.runs.configs, &c) {
        Ok(f) => f,
        Err(why) => {
            ide.note(Tone::Error, &format!("'{}' did not start", c.name), &why);
            return;
        }
    };
    if ide.settings.autosave {
        ide.save_all();
    }
    // Starting it again while it waits starts it once.
    ide.runs.waiting.retain(|w| w.config.name != c.name);
    ide.runs.waiting.push(Waiting {
        config: c,
        debug,
        after: None,
        first,
        tab: None,
    });
    advance(ide);
}

/// Runs this run's configuration again, in its tab.
pub fn rerun(ide: &mut Ide, id: u64) {
    let Some(r) = ide.runs.list.iter().find(|r| r.console.id == id) else {
        return;
    };
    let (config, debug, running) = (r.config.clone(), r.debug, r.console.running());
    if let Some(why) = config.problem(&ide.runs.configs) {
        ide.note(Tone::Error, &format!("'{}' did not start", config.name), &why);
        return;
    }
    if ide.settings.autosave {
        ide.save_all();
    }
    ide.runs.stop_run(id);
    ide.runs.waiting.push(Waiting {
        config,
        debug,
        after: running.then_some((id, false)),
        first: Vec::new(),
        tab: Some(id),
    });
    advance(ide);
}

/// Moves on what waits: starts the next configuration whose turn it is.
fn advance(ide: &mut Ide) {
    let mut i = 0;
    while i < ide.runs.waiting.len() {
        let w = &ide.runs.waiting[i];
        if let Some((id, must)) = w.after {
            match ide.runs.list.iter().find(|r| r.console.id == id) {
                Some(r) if r.console.running() => {
                    i += 1;
                    continue;
                }
                Some(r) if must && r.console.ended.flatten() != Some(0) => {
                    let w = ide.runs.waiting.remove(i);
                    let what = r.config.name.clone();
                    ide.note(
                        Tone::Error,
                        &format!("'{}' did not start", w.config.name),
                        &format!("'{what}', which runs before it, failed."),
                    );
                    continue;
                }
                _ => {}
            }
        }
        let mut w = ide.runs.waiting.remove(i);
        if !w.first.is_empty() {
            let name = w.first.remove(0);
            let Some(b) = ide.runs.configs.iter().find(|c| c.name == name).cloned() else {
                ide.note(
                    Tone::Error,
                    &format!("'{}' did not start", w.config.name),
                    &format!("'{name}' no longer exists."),
                );
                continue;
            };
            if let Some(id) = launch(ide, b, false, None) {
                w.after = Some((id, true));
                ide.runs.waiting.insert(i, w);
                i += 1;
            }
            continue;
        }
        // One run at a time, unless it may run more than once: the one that goes on
        // stops, and this starts when it has.
        if !w.config.parallel && w.tab.is_none() {
            let going = ide
                .runs
                .list
                .iter()
                .find(|r| r.config.name == w.config.name && r.console.running())
                .map(|r| r.console.id);
            if let Some(id) = going {
                ide.runs.stop_run(id);
                w.after = Some((id, false));
                w.tab = Some(id);
                ide.runs.waiting.insert(i, w);
                i += 1;
                continue;
            }
        }
        launch(ide, w.config, w.debug, w.tab);
    }
}

/// Starts it now; the id of its run.
fn launch(ide: &mut Ide, c: RunConfig, debug: bool, tab: Option<u64>) -> Option<u64> {
    let project = ide.project.clone()?;
    let registry = ide.registry.clone();
    let Some(kind) = registry.run_type(&c.kind) else {
        ide.note(
            Tone::Error,
            "It cannot be run",
            &format!("No plugin knows the kind \"{}\".", c.kind),
        );
        return None;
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
    let variables = c.variables(&project.root);
    let mut launch: Launch = match launch.and_then(|l| variables.map(|v| (l, v))) {
        Ok((mut l, v)) => {
            l.env.extend(v);
            l
        }
        Err(why) => {
            ide.note(Tone::Error, &format!("'{}' did not start", c.name), &why);
            return None;
        }
    };
    if !c.dir.is_empty() {
        launch.dir = project.root.join(&c.dir);
    }
    Some(begin(ide, c, &launch, debugger, tab))
}

/// Runs a command of a plugin, with its output in the Run window.
pub fn start_launch(ide: &mut Ide, c: RunConfig, launch: Launch) {
    ide.save_all();
    begin(ide, c, &launch, None, None);
}

fn begin(ide: &mut Ide, c: RunConfig, launch: &Launch, debugger: Option<Arc<dyn Debugger>>, tab: Option<u64>) -> u64 {
    let root = ide.project.as_ref().map(|p| p.root.clone()).unwrap_or_default();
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
    // Its tab: the one it replaces, else one of the same configuration that has
    // ended, else a new one, numbered when others of it run.
    let at = tab
        .and_then(|t| ide.runs.list.iter().position(|r| r.console.id == t))
        .or_else(|| {
            ide.runs
                .list
                .iter()
                .position(|r| r.config.name == c.name && !r.console.running())
        });
    let others = ide.runs.list.iter().filter(|r| r.config.name == c.name).count();
    let title = match at {
        Some(i) => ide.runs.list[i].console.title.clone(),
        None if others > 0 => format!("{} ({})", c.name, others + 1),
        None => c.name.clone(),
    };
    let mut console = Console::start(id, &title, &ide.env, launch, &root, &ide.ctx);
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
    match at {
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
    id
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
    if !ide.runs.waiting.is_empty() {
        advance(ide);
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

    fn config(name: &str, before: &[&str]) -> RunConfig {
        RunConfig {
            name: name.into(),
            kind: "npm".into(),
            target: name.into(),
            before: before.iter().map(|b| (*b).to_string()).collect(),
            ..RunConfig::default()
        }
    }

    #[test]
    fn what_runs_first_runs_deepest_first_and_once() {
        let all = [
            config("dev", &["build", "lint"]),
            config("build", &["lint"]),
            config("lint", &[]),
        ];
        assert_eq!(before(&all, &all[0]), Ok(vec!["lint".to_string(), "build".to_string()]));
        let looped = [config("a", &["b"]), config("b", &["a"])];
        assert!(before(&looped, &looped[0]).is_err());
        let gone = [config("a", &["nope"])];
        assert!(before(&gone, &gone[0]).is_err());
    }

    #[test]
    fn temporary_configurations_stay_few_and_never_take_a_saved_name() {
        let mut runs = Runs::default();
        runs.set_configs(vec![config("dev", &[])]);
        // The same thing as a saved one runs the saved one.
        let same = runs.add_temporary(RunConfig {
            name: "x".into(),
            ..config("dev", &[])
        });
        assert_eq!(same.name, "dev");
        let t = runs.add_temporary(RunConfig {
            target: "other".into(),
            ..config("dev", &[])
        });
        assert_eq!(t.name, "dev (2)");
        assert!(t.temporary);
        for i in 0..8 {
            runs.add_temporary(config(&format!("file{i}.js"), &[]));
        }
        assert_eq!(runs.temporary.len(), TEMPORARY);
        assert_eq!(runs.configs.iter().filter(|c| c.temporary).count(), TEMPORARY);
        // Read again from the project, the temporary ones stay.
        runs.set_configs(vec![config("dev", &[])]);
        assert_eq!(runs.configs.len(), 1 + TEMPORARY);
    }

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
