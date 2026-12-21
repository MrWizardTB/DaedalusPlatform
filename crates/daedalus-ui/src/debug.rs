//! Breakpoints and the program that is being debugged.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};

use daedalus_platform::ext::{Breakpoint, DebugCommand, DebugEvent, Debugger, Frame, Value};

use crate::console::Console;
use crate::ide::{Ide, Tone};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Connecting,
    Running,
    Paused(String),
}

pub struct Session {
    pub console: u64,
    commands: Sender<DebugCommand>,
    pub state: State,
    pub frames: Vec<Frame>,
    pub frame: usize,
    pub children: HashMap<String, Vec<Value>>,
    pub open: HashSet<String>,
    /// What was asked in the field, and the answers.
    pub asked: Vec<(String, Option<Result<Value, String>>)>,
}

impl Session {
    pub fn paused(&self) -> bool {
        matches!(self.state, State::Paused(_))
    }

    pub fn send(&self, c: DebugCommand) {
        self.commands.send(c).ok();
    }

    pub fn expand(&mut self, reference: &str) {
        if !self.open.remove(reference) {
            self.open.insert(reference.into());
            if !self.children.contains_key(reference) {
                self.send(DebugCommand::Expand(reference.into()));
            }
        }
    }

    /// Shows the nearest variables of the chosen frame.
    pub fn open_scope(&mut self) {
        let near = self
            .frames
            .get(self.frame)
            .and_then(|f| f.scopes.first()?.reference.clone());
        if let Some(r) = near.filter(|r| !self.open.contains(r)) {
            self.expand(&r);
        }
    }

    pub fn evaluate(&mut self, text: &str) {
        self.asked.push((text.into(), None));
        self.send(DebugCommand::Evaluate {
            frame: self.frame,
            text: text.into(),
        });
    }
}

#[derive(Default)]
pub struct Debug {
    pub breakpoints: Vec<Breakpoint>,
    pub session: Option<Session>,
}

impl Debug {
    pub fn has(&self, file: &Path, line: usize) -> bool {
        self.breakpoints.iter().any(|b| b.line == line && b.file == file)
    }

    pub fn toggle(&mut self, file: &Path, line: usize) {
        match self.breakpoints.iter().position(|b| b.line == line && b.file == file) {
            Some(i) => drop(self.breakpoints.remove(i)),
            None => self.breakpoints.push(Breakpoint {
                file: file.into(),
                line,
                condition: String::new(),
            }),
        }
        if let Some(s) = &self.session {
            s.send(DebugCommand::Breakpoints(self.breakpoints.clone()));
        }
    }

    /// The line of the chosen frame, if it is in this file.
    pub fn line_in(&self, file: &Path) -> Option<usize> {
        let s = self.session.as_ref().filter(|s| s.paused())?;
        let f = s.frames.get(s.frame)?;
        (f.file.as_deref() == Some(file)).then_some(f.line)
    }

    pub fn paused(&self) -> bool {
        self.session.as_ref().is_some_and(Session::paused)
    }

    pub fn send(&self, c: DebugCommand) {
        if let Some(s) = &self.session {
            s.send(c);
        }
    }
}

pub fn begin(ide: &mut Ide, console: &mut Console, debugger: Arc<dyn Debugger>) {
    let (lines, output) = channel();
    let (commands, orders) = channel();
    console.lines = Some(lines);
    let id = console.id;
    let post = ide.jobs.post();
    let breakpoints = ide.debug.breakpoints.clone();
    std::thread::spawn(move || {
        let events = Box::new(move |e| {
            post.send(move |ide: &mut Ide| receive(ide, id, e));
        });
        debugger.run(breakpoints, output, orders, events);
    });
    ide.debug.session = Some(Session {
        console: id,
        commands,
        state: State::Connecting,
        frames: Vec::new(),
        frame: 0,
        children: HashMap::new(),
        open: HashSet::new(),
        asked: Vec::new(),
    });
}

fn receive(ide: &mut Ide, id: u64, e: DebugEvent) {
    let Some(s) = ide.debug.session.as_mut().filter(|s| s.console == id) else {
        return;
    };
    match e {
        DebugEvent::Ready => s.state = State::Running,
        DebugEvent::Paused { reason, frames } => {
            s.state = State::Paused(reason);
            s.frames = frames;
            // The first frame that is the user's own code.
            let root = ide.project.as_ref().map(|p| p.root.clone()).unwrap_or_default();
            let own = |f: &Frame| {
                f.file.as_ref().is_some_and(|p| {
                    p.strip_prefix(&root).is_ok_and(|r| {
                        !r.iter()
                            .any(|d| d.to_str().is_some_and(|d| ide.registry.is_generated(d)))
                    })
                })
            };
            s.frame = s.frames.iter().position(own).unwrap_or(0);
            s.children.clear();
            s.open.clear();
            s.open_scope();
            ide.show_window("debug");
            show_frame(ide);
        }
        DebugEvent::Resumed => {
            s.state = State::Running;
            s.frames.clear();
        }
        DebugEvent::Children { reference, values } => {
            s.children.insert(reference, values);
        }
        DebugEvent::Evaluated { text, result } => {
            if let Some(a) = s.asked.iter_mut().find(|a| a.0 == text && a.1.is_none()) {
                a.1 = Some(result);
            }
        }
        DebugEvent::Failed(why) => {
            ide.debug.session = None;
            ide.note(Tone::Error, "The debugger did not connect", &why);
        }
        DebugEvent::Ended => ide.debug.session = None,
    }
}

/// Shows where the program stands.
pub fn show_frame(ide: &mut Ide) {
    let place = ide
        .debug
        .session
        .as_ref()
        .and_then(|s| s.frames.get(s.frame))
        .and_then(|f| Some((f.file.clone()?, f.line)));
    if let Some((file, line)) = place.filter(|p| p.0.is_file()) {
        ide.open_at(&file, line, 0);
    }
}

pub fn ended(ide: &mut Ide, console: u64) {
    if ide.debug.session.as_ref().is_some_and(|s| s.console == console) {
        ide.debug.session = None;
    }
}
