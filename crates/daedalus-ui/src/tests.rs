//! Runs of tests: what the last one found, for the Tests window and the marks beside
//! the tests. A plugin's run type says which runs are tests and reads their results.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use daedalus_platform::ext::{Outcome, RunConfig, TestCase, TestMark, TestPick, TestReport};

use crate::ide::{Ide, Tone};

/// What the Tests window shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chosen {
    Case(usize),
    Error(usize),
}

#[derive(Default)]
pub struct Tests {
    /// The configuration of the last run.
    pub config: Option<RunConfig>,
    /// The run going on, by its console.
    pub run: Option<u64>,
    pub report: Option<TestReport>,
    /// Why there are no results.
    pub missing: Option<String>,
    pub chosen: Option<Chosen>,
    pub hide_passed: bool,
    pub began: Option<Instant>,
    pub took: Option<Duration>,
    /// The width of the tree, beside what was chosen.
    pub tree: f32,
    /// Tests to run at the next frame, asked for from the editor's margin.
    pub queued: Vec<TestPick>,
    /// The next run is of some tests only: the others keep what they had.
    part: bool,
    /// The results before a run of some tests only.
    before: Option<TestReport>,
}

impl Tests {
    pub fn running(&self) -> bool {
        self.run.is_some()
    }

    pub fn count(&self, o: Outcome) -> usize {
        self.report
            .as_ref()
            .map_or(0, |r| r.cases.iter().filter(|c| c.outcome == o).count())
    }

    /// The tests that failed, and files that did not run, to run again.
    pub fn failed(&self) -> Vec<TestPick> {
        let Some(r) = &self.report else { return Vec::new() };
        let mut picks: Vec<TestPick> = r
            .cases
            .iter()
            .filter(|c| c.outcome == Outcome::Failed)
            .map(|c| TestPick {
                file: c.file.clone(),
                groups: c.groups.clone(),
                name: c.name.clone(),
                line: c.line,
                group: false,
            })
            .collect();
        for (file, _) in &r.errors {
            if let Some(file) = file {
                picks.push(TestPick {
                    file: file.clone(),
                    groups: Vec::new(),
                    name: String::new(),
                    line: None,
                    group: true,
                });
            }
        }
        picks
    }

    /// How the last run left the test or group `m` in `file`: `None` if it did not
    /// run it.
    pub fn outcome_of(&self, file: &Path, m: &TestMark) -> Option<Outcome> {
        let r = self.report.as_ref()?;
        // The tests run from this line (an `each` gives several), else by name.
        let here: Vec<Outcome> = r
            .cases
            .iter()
            .filter(|c| c.file == file && c.line == Some(m.line))
            .map(|c| c.outcome)
            .collect();
        if !here.is_empty() {
            return here.into_iter().fold(None, worse);
        }
        let mut inside = m.groups.clone();
        inside.push(m.name.clone());
        let found = r.cases.iter().filter(|c| c.file == file).filter(|c| {
            if m.group {
                // A group named "" is the whole file.
                m.name.is_empty() || c.groups.starts_with(&inside)
            } else {
                c.line == Some(m.line) || (c.groups == m.groups && c.name == m.name)
            }
        });
        found.map(|c| c.outcome).fold(None, worse)
    }
}

/// The results of a run of some tests laid over those of the run before: a test the
/// new run left out (the tools call it skipped) keeps what it had, the others what
/// they have now, and new ones are added.
pub fn merged(before: TestReport, now: TestReport) -> TestReport {
    let same = |a: &TestCase, b: &TestCase| a.file == b.file && a.groups == b.groups && a.name == b.name;
    // The files the new run had: they say again whether they load.
    let ran: Vec<PathBuf> = now
        .cases
        .iter()
        .map(|c| c.file.clone())
        .chain(now.errors.iter().filter_map(|e| e.0.clone()))
        .collect();
    let mut out = before;
    for c in now.cases {
        match out.cases.iter_mut().find(|o| same(o, &c)) {
            Some(_) if c.outcome == Outcome::Skipped => {}
            Some(o) => *o = c,
            None => out.cases.push(c),
        }
    }
    out.errors.retain(|(f, _)| f.as_ref().is_some_and(|f| !ran.contains(f)));
    out.errors.extend(now.errors);
    out
}

/// The worse of two: a failure over all, a pass over a skip.
pub fn worse(a: Option<Outcome>, b: Outcome) -> Option<Outcome> {
    Some(match (a, b) {
        (Some(Outcome::Failed), _) | (_, Outcome::Failed) => Outcome::Failed,
        (Some(Outcome::Passed), _) | (_, Outcome::Passed) => Outcome::Passed,
        _ => Outcome::Skipped,
    })
}

/// Runs what the margin asked for, once the editors are back in their tabs (so the
/// file is saved with what was just typed).
pub fn tick(ide: &mut Ide) {
    if !ide.tests.queued.is_empty() {
        let picks = std::mem::take(&mut ide.tests.queued);
        run(ide, picks);
    }
}

/// Starts a configuration whose results show in the Tests window.
pub fn began(ide: &mut Ide, c: &RunConfig, console: u64) {
    let t = &mut ide.tests;
    t.config = Some(c.clone());
    t.run = Some(console);
    t.before = if std::mem::take(&mut t.part) {
        t.report.take()
    } else {
        None
    };
    t.report = None;
    t.missing = None;
    t.chosen = None;
    t.began = Some(Instant::now());
    t.took = None;
}

/// A run has ended: the results of the Tests window's run are read. Whether it was
/// that run.
pub fn ended(ide: &mut Ide, console: u64, stopped: bool) -> bool {
    if ide.tests.run != Some(console) {
        return false;
    }
    ide.tests.run = None;
    ide.tests.took = ide.tests.began.map(|b| b.elapsed());
    let Some(c) = ide.tests.config.clone() else { return true };
    let (Some(project), Some(kind)) = (ide.project.clone(), ide.registry.run_type(&c.kind)) else {
        return true;
    };
    match kind.report(&c, &project, &ide.env) {
        Some(Ok(r)) => {
            let before = ide.tests.before.take();
            ide.tests.report = Some(match before {
                Some(b) => merged(b, r),
                None => r,
            });
        }
        Some(Err(e)) => ide.tests.missing = Some(e),
        None if stopped => ide.tests.missing = Some("Stopped before the tests had results.".into()),
        None => {
            ide.tests.missing = Some("The run ended without results. Its output says why.".into());
        }
    }
    // The first failure is chosen, so its message is in view at once.
    let first = ide.tests.report.as_ref().and_then(|r| {
        r.cases
            .iter()
            .position(|c| c.outcome == Outcome::Failed)
            .map(Chosen::Case)
            .or((!r.errors.is_empty()).then_some(Chosen::Error(0)))
    });
    ide.tests.chosen = first;
    let failed = ide.tests.count(Outcome::Failed) + ide.tests.report.as_ref().map_or(0, |r| r.errors.len());
    if failed > 0 && ide.layout.bottom != "tests" {
        let title = if failed == 1 {
            "1 test failed".to_string()
        } else {
            format!("{failed} tests failed")
        };
        ide.note_with(
            Tone::Error,
            &title,
            &c.name,
            vec![(
                "Show Tests".to_string(),
                Rc::new(|ide: &mut Ide| ide.show_window("tests")),
            )],
        );
    }
    true
}

/// Runs these tests (or groups) by themselves, with the tool of the file they are in.
pub fn run(ide: &mut Ide, picks: Vec<TestPick>) {
    let Some(first) = picks.first() else { return };
    let Some(project) = ide.project.clone() else { return };
    let base = ide.runs.for_file(&first.file, ide).or_else(|| ide.tests.config.clone());
    let Some(base) = base else { return };
    let Some(kind) = ide.registry.run_type(&base.kind) else {
        return;
    };
    match kind.only(&base, &project, &picks) {
        Some(c) => {
            ide.tests.part = true;
            crate::run::start_temporary(ide, c, false);
            // It did not start (not trusted, no packages): nothing to keep for.
            if !ide.tests.running() {
                ide.tests.part = false;
            }
        }
        None => ide.note(Tone::Warning, "These tests cannot be run by themselves", &base.name),
    }
}

/// Runs the last run again.
pub fn rerun(ide: &mut Ide) {
    if let Some(c) = ide.tests.config.clone() {
        crate::run::start(ide, c, false);
    }
}

pub fn rerun_failed(ide: &mut Ide) {
    let picks = ide.tests.failed();
    if !picks.is_empty() {
        run(ide, picks);
    }
}

/// The place to go to for a test: where it failed, else where it is written.
pub fn place(c: &TestCase) -> (PathBuf, usize) {
    c.failed_at
        .clone()
        .unwrap_or_else(|| (c.file.clone(), c.line.unwrap_or(0)))
}

#[cfg(test)]
mod merging {
    use super::*;

    fn case(name: &str, outcome: Outcome) -> TestCase {
        TestCase {
            file: "/p/a.test.js".into(),
            groups: vec!["g".into()],
            name: name.into(),
            line: None,
            outcome,
            millis: None,
            message: String::new(),
            failed_at: None,
        }
    }

    #[test]
    fn tests_left_out_of_a_rerun_keep_their_results() {
        let before = TestReport {
            cases: vec![case("a", Outcome::Passed), case("b", Outcome::Failed)],
            errors: vec![(Some("/p/a.test.js".into()), "did not load".into())],
        };
        let now = TestReport {
            cases: vec![
                case("a", Outcome::Skipped),
                case("b", Outcome::Passed),
                case("c", Outcome::Passed),
            ],
            errors: Vec::new(),
        };
        let m = merged(before, now);
        let got: Vec<_> = m.cases.iter().map(|c| (c.name.as_str(), c.outcome)).collect();
        assert_eq!(
            got,
            vec![("a", Outcome::Passed), ("b", Outcome::Passed), ("c", Outcome::Passed)]
        );
        assert!(m.errors.is_empty(), "the file ran again, so its old error is gone");
    }
}
