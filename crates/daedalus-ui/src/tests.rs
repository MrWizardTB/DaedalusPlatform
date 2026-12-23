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
    /// The version of each open file's text when the results came: lines in them are
    /// trusted only while it has not changed.
    versions: Vec<(PathBuf, u64)>,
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
        // A test failed in several browsers is run once.
        picks.dedup_by(|a, b| a.file == b.file && a.groups == b.groups && a.name == b.name);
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

    /// Whether lines of the results can be trusted for `file`, whose text is now at
    /// `version`: it has not changed since they came.
    pub fn fresh(&self, file: &Path, version: u64, dirty: bool) -> bool {
        match self.versions.iter().find(|(f, _)| f == file) {
            Some((_, v)) => *v == version,
            None => !dirty,
        }
    }

    /// How the last run left the test or group `m` in `file`: `None` if it did not
    /// run it. Tests are found by their names (lines move as one types); a name filled
    /// in at run time by its line, while the file is as it was then.
    pub fn outcome_of(&self, file: &Path, m: &TestMark, fresh: bool) -> Option<Outcome> {
        let r = self.report.as_ref()?;
        let in_file = || r.cases.iter().filter(move |c| c.file == file);
        if m.filled && fresh {
            let here = in_file()
                .filter(|c| c.line == Some(m.line))
                .map(|c| c.outcome)
                .fold(None, worse);
            if here.is_some() {
                return here;
            }
        }
        let mut inside = m.groups.clone();
        inside.push(m.name.clone());
        in_file()
            .filter(|c| {
                if m.group {
                    // A group named "" is the whole file.
                    m.name.is_empty() || c.groups.starts_with(&inside)
                } else {
                    c.groups == m.groups && c.name == m.name
                }
            })
            .map(|c| c.outcome)
            .fold(None, worse)
    }
}

/// The results of a run of some tests laid over those of the run before: a test the
/// new run left out (the tools call it skipped) keeps what it had, the others what
/// they have now, and new ones are added.
pub fn merged(before: TestReport, now: TestReport) -> TestReport {
    let same = |a: &TestCase, b: &TestCase| {
        a.file == b.file && a.groups == b.groups && a.name == b.name && a.project == b.project
    };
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
            // Left out: what it had, where it is written now.
            Some(o) if c.outcome == Outcome::Skipped => o.line = c.line.or(o.line),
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
    let report = kind.report(&c, &project, &ide.env);
    let files: Vec<PathBuf> = report
        .iter()
        .flatten()
        .flat_map(|r| r.cases.iter().map(|c| c.file.clone()))
        .collect();
    ide.tests.versions = ide
        .tabs
        .iter()
        .filter_map(|t| match &t.content {
            crate::ide::Content::Editor(e) if files.contains(&e.path) => Some((e.path.clone(), e.buffer.version())),
            _ => None,
        })
        .collect();
    match report {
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
    // Lines as the files are now: a test may have moved since it ran.
    let mut picks = picks;
    for pick in picks.iter_mut().filter(|p| !p.group) {
        let open = ide.tabs.iter().find_map(|t| match &t.content {
            crate::ide::Content::Editor(e) if e.path == pick.file => Some((
                e.buffer.rope().to_string(),
                ide.tests.fresh(&e.path, e.buffer.version(), e.buffer.is_dirty()),
            )),
            _ => None,
        });
        let (text, fresh) = open.unwrap_or_else(|| (std::fs::read_to_string(&pick.file).unwrap_or_default(), true));
        let found = kind
            .tests_in(&project, &pick.file, &text)
            .into_iter()
            .find(|m| !m.group && m.groups == pick.groups && m.name == pick.name);
        match found {
            Some(m) => pick.line = Some(m.line),
            // Not found by its name (filled in at run time) and the file changed since:
            // its old line may hold another test now, so it runs by its name only.
            None if !fresh => pick.line = None,
            None => {}
        }
    }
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
            project: String::new(),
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

    #[test]
    fn each_browser_keeps_its_own_result() {
        let in_ = |p: &str, o| TestCase {
            project: p.into(),
            ..case("a", o)
        };
        let before = TestReport {
            cases: vec![in_("chromium", Outcome::Failed), in_("firefox", Outcome::Failed)],
            errors: Vec::new(),
        };
        let now = TestReport {
            cases: vec![in_("chromium", Outcome::Passed), in_("firefox", Outcome::Passed)],
            errors: Vec::new(),
        };
        let m = merged(before, now);
        assert!(m.cases.iter().all(|c| c.outcome == Outcome::Passed));
        assert_eq!(m.cases.len(), 2);
    }

    #[test]
    fn marks_find_their_tests_by_name_after_lines_moved() {
        let t = Tests {
            report: Some(TestReport {
                cases: vec![TestCase {
                    line: Some(4),
                    ..case("a", Outcome::Passed)
                }],
                errors: Vec::new(),
            }),
            ..Tests::default()
        };
        let file = Path::new("/p/a.test.js");
        let mark = |line, name: &str, group, filled| TestMark {
            line,
            groups: if group { Vec::new() } else { vec!["g".into()] },
            name: name.into(),
            group,
            filled,
        };
        // Moved down by six lines: still its own.
        assert_eq!(
            t.outcome_of(file, &mark(10, "a", false, false), false),
            Some(Outcome::Passed)
        );
        // Another test now on its old line is not given its result.
        assert_eq!(t.outcome_of(file, &mark(4, "b", false, false), false), None);
        // A filled-in name goes by its line only while the file is as it was.
        assert_eq!(
            t.outcome_of(file, &mark(4, "x", true, true), true),
            Some(Outcome::Passed)
        );
        assert_eq!(t.outcome_of(file, &mark(4, "x", true, true), false), None);
    }
}
