//! The Tests window: the tests of the last run in their files and groups, and why
//! the chosen one failed.

use std::path::PathBuf;

use daedalus_platform::ext::{Outcome, TestCase};
use egui::{Align2, Rect, ScrollArea, Stroke, Ui, UiBuilder, pos2, vec2};

use crate::ext::{Side, ToolWindow};
use crate::ide::Ide;
use crate::tests::{self, Chosen, worse};
use crate::widgets::{self, empty, icon_button, row, text};
use crate::{icons, theme};

pub struct Tests;

impl ToolWindow for Tests {
    fn id(&self) -> &'static str {
        "tests"
    }
    fn title(&self) -> &'static str {
        "Tests"
    }
    fn icon(&self) -> &'static str {
        "tests"
    }
    fn side(&self) -> Side {
        Side::Bottom
    }
    fn alert(&self, ide: &Ide) -> bool {
        ide.tests.running()
    }

    fn header(&mut self, ui: &mut Ui, ide: &mut Ide) {
        let t = &ide.tests;
        let (some, running, failed) = (t.config.is_some(), t.running(), !t.failed().is_empty());
        ui.add_enabled_ui(some && !running, |ui| {
            if icon_button(ui, "rerun", "Run Again", false).clicked() {
                tests::rerun(ide);
            }
        });
        ui.add_enabled_ui(failed && !running, |ui| {
            if icon_button(ui, "rerun-failed", "Run the Failed Tests Again", false).clicked() {
                tests::rerun_failed(ide);
            }
        });
        ui.add_enabled_ui(running, |ui| {
            if icon_button(ui, "stop", "Stop", false).clicked()
                && let Some(c) = ide.tests.config.clone()
            {
                ide.runs.stop(&c.name);
            }
        });
        let shown = !ide.tests.hide_passed;
        if icon_button(
            ui,
            "check",
            if shown {
                "Hide Passed Tests"
            } else {
                "Show Passed Tests"
            },
            shown,
        )
        .clicked()
        {
            ide.tests.hide_passed = shown;
        }
        ui.add_enabled_ui(some, |ui| {
            if icon_button(ui, "play", "Show the Output", false).clicked() {
                output(ide);
            }
        });
    }

    fn ui(&mut self, ui: &mut Ui, ide: &mut Ide) {
        let p = theme::p();
        let all = ui.available_rect_before_wrap();
        ui.painter().rect_filled(all, 0.0, p.editor);
        let Some(config) = ide.tests.config.clone() else {
            empty(
                ui,
                "No tests have run",
                "Run a test file, or the mark beside a test, to see its results here.",
            );
            return;
        };
        let summary = Rect::from_min_size(all.min, vec2(all.width(), 30.0));
        self.summary(ui, ide, summary, &config.name);
        let body = Rect::from_min_max(pos2(all.left(), summary.bottom()), all.max);
        ui.painter()
            .hline(all.x_range(), summary.bottom(), Stroke::new(1.0, p.line));
        let mut inner = ui.new_child(UiBuilder::new().max_rect(body));
        if ide.tests.report.is_none() {
            if ide.tests.running() {
                empty(&mut inner, "Running…", "The results show when the run ends.");
            } else {
                let why = ide.tests.missing.clone().unwrap_or_default();
                empty(&mut inner, "No results", &why);
                let r = inner.available_rect_before_wrap();
                let at = Rect::from_center_size(
                    pos2(r.center().x, r.top() + (r.height() * 0.38).min(150.0) + 48.0),
                    vec2(160.0, 26.0),
                );
                if inner.put(at, egui::Button::new("Show the Output")).clicked() {
                    output(ide);
                }
            }
            ui.advance_cursor_after_rect(all);
            return;
        }
        let details = ide
            .tests
            .chosen
            .is_some_and(|c| message_of(ide, c).is_some_and(|m| !m.is_empty()));
        if ide.tests.tree <= 0.0 {
            ide.tests.tree = (body.width() * 0.45).round();
        }
        let split = if details {
            ide.tests.tree.clamp(220.0, (body.width() - 220.0).max(220.0))
        } else {
            body.width()
        };
        let left = Rect::from_min_size(body.min, vec2(split, body.height()));
        let mut tree = ui.new_child(UiBuilder::new().max_rect(left));
        self.tree(&mut tree, ide);
        if details {
            let line = Rect::from_min_max(pos2(left.right(), body.top()), pos2(left.right() + 1.0, body.bottom()));
            ui.painter()
                .vline(left.right(), body.y_range(), Stroke::new(1.0, p.line));
            let mut size = ide.tests.tree;
            widgets::splitter(
                ui,
                "tests-split",
                line,
                true,
                true,
                &mut size,
                220.0..=body.width() - 220.0,
            );
            ide.tests.tree = size;
            let right = Rect::from_min_max(pos2(left.right() + 1.0, body.top()), body.max);
            let mut side = ui.new_child(UiBuilder::new().max_rect(right.shrink2(vec2(12.0, 8.0))));
            self.details(&mut side, ide);
        }
        ui.advance_cursor_after_rect(all);
    }
}

impl Tests {
    fn summary(&self, ui: &mut Ui, ide: &Ide, r: Rect, name: &str) {
        let p = theme::p();
        let t = &ide.tests;
        let (passed, failed, skipped) = (
            t.count(Outcome::Passed),
            t.count(Outcome::Failed),
            t.count(Outcome::Skipped),
        );
        let broken = t.report.as_ref().map_or(0, |r| r.errors.len());
        let (icon, color) = if t.running() {
            ("play", p.dim)
        } else if failed + broken > 0 {
            ("test-failed", p.red)
        } else if t.report.is_some() {
            ("test-passed", p.green)
        } else {
            ("test-skipped", p.faint)
        };
        icons::mono(ui.painter(), icon, pos2(r.left() + 20.0, r.center().y), 16.0, color);
        let mut words = Vec::new();
        if t.running() {
            words.push("Running".to_string());
        }
        if failed > 0 {
            words.push(format!("{failed} failed"));
        }
        if broken > 0 {
            words.push(if broken == 1 {
                "1 file did not run".into()
            } else {
                format!("{broken} files did not run")
            });
        }
        if passed > 0 {
            words.push(format!("{passed} passed"));
        }
        if skipped > 0 {
            words.push(format!("{skipped} skipped"));
        }
        if words.is_empty() {
            words.push(
                if t.report.is_some() {
                    "No tests ran"
                } else {
                    "No results"
                }
                .to_string(),
            );
        }
        let mut s = words.join(", ");
        if let Some(d) = t.took {
            s.push_str(&format!(" in {:.1} s", d.as_secs_f32()));
        }
        let end = text(
            ui.painter(),
            pos2(r.left() + 36.0, r.center().y),
            Align2::LEFT_CENTER,
            &s,
            theme::medium(13.0),
            p.text,
            r.width() * 0.6,
        );
        text(
            ui.painter(),
            pos2(end.right() + 12.0, r.center().y),
            Align2::LEFT_CENTER,
            name,
            theme::ui(12.0),
            p.faint,
            r.right() - end.right() - 24.0,
        );
    }

    fn tree(&self, ui: &mut Ui, ide: &mut Ide) {
        let p = theme::p();
        let rows = rows(ide);
        let root = ide.project.as_ref().map(|p| p.root.clone()).unwrap_or_default();
        let mut go = None;
        let mut pick = None;
        ui.spacing_mut().item_spacing.y = 0.0;
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.add_space(4.0);
            for r in &rows {
                let chosen = r.chosen.is_some() && r.chosen == ide.tests.chosen;
                let (rect, resp) = row(ui, 24.0, chosen, &r.label);
                let x = rect.left() + 20.0 + r.depth as f32 * 18.0;
                let y = rect.center().y;
                let (icon, color) = look(r.outcome);
                icons::mono(ui.painter(), icon, pos2(x, y), 15.0, color);
                let label = if r.depth == 0 {
                    r.path
                        .as_ref()
                        .map(|f| f.strip_prefix(&root).unwrap_or(f).to_string_lossy().into_owned())
                        .unwrap_or_else(|| r.label.clone())
                } else {
                    r.label.clone()
                };
                let font = if r.depth == 0 {
                    theme::medium(13.0)
                } else {
                    theme::ui(13.0)
                };
                let end = text(
                    ui.painter(),
                    pos2(x + 14.0, y),
                    Align2::LEFT_CENTER,
                    &label,
                    font,
                    if r.outcome == Some(Outcome::Skipped) {
                        p.dim
                    } else {
                        p.text
                    },
                    rect.right() - x - 90.0,
                );
                if let Some(ms) = r.millis.filter(|ms| *ms >= 1.0) {
                    text(
                        ui.painter(),
                        pos2(rect.right() - 16.0, y),
                        Align2::RIGHT_CENTER,
                        &format!("{} ms", ms.round()),
                        theme::ui(12.0),
                        p.faint,
                        (rect.right() - end.right() - 24.0).max(0.0),
                    );
                }
                if resp.clicked() {
                    pick = r.chosen;
                }
                if resp.double_clicked() {
                    go = r.place.clone();
                }
            }
        });
        if let Some(c) = pick {
            ide.tests.chosen = Some(c);
        }
        if let Some((f, l)) = go {
            ide.open_at(&f, l, 0);
        }
    }

    fn details(&self, ui: &mut Ui, ide: &mut Ide) {
        let p = theme::p();
        let Some(c) = ide.tests.chosen else { return };
        let Some(message) = message_of(ide, c) else { return };
        let (title, place) = match c {
            Chosen::Case(i) => {
                let Some(case) = ide.tests.report.as_ref().and_then(|r| r.cases.get(i)) else {
                    return;
                };
                let mut name = case.groups.clone();
                name.push(case.name.clone());
                (name.join(" › "), Some(tests::place(case)))
            }
            Chosen::Error(i) => {
                let Some((f, _)) = ide.tests.report.as_ref().and_then(|r| r.errors.get(i)) else {
                    return;
                };
                let name = f
                    .as_ref()
                    .and_then(|f| f.file_name())
                    .map_or("The run".to_string(), |n| {
                        format!("{} did not run", n.to_string_lossy())
                    });
                (name, f.clone().map(|f| (f, 0)))
            }
        };
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(&title).font(theme::medium(13.0)).color(p.text));
            if let Some((f, l)) = &place {
                let name = f.file_name().unwrap_or_default().to_string_lossy();
                if widgets::link(ui, &format!("{name}:{}", l + 1)).clicked() {
                    ide.open_at(f, *l, 0);
                }
            }
        });
        ui.add_space(6.0);
        ScrollArea::both()
            .auto_shrink(false)
            .id_salt("test-message")
            .show(ui, |ui| {
                ui.label(egui::RichText::new(message).font(theme::mono(12.0)).color(p.text));
            });
    }
}

/// A line of the tree.
struct Row {
    depth: usize,
    label: String,
    outcome: Option<Outcome>,
    millis: Option<f64>,
    chosen: Option<Chosen>,
    /// The file of a file's line.
    path: Option<PathBuf>,
    place: Option<(PathBuf, usize)>,
}

fn look(o: Option<Outcome>) -> (&'static str, egui::Color32) {
    let p = theme::p();
    match o {
        Some(Outcome::Passed) => ("test-passed", p.green),
        Some(Outcome::Failed) => ("test-failed", p.red),
        Some(Outcome::Skipped) | None => ("test-skipped", p.faint),
    }
}

/// The files of the last run with the groups and tests in them, in the order the
/// tool gave them; passed tests left out when they are hidden.
fn rows(ide: &Ide) -> Vec<Row> {
    let Some(r) = &ide.tests.report else { return Vec::new() };
    let hide = ide.tests.hide_passed;
    let mut files: Vec<PathBuf> = Vec::new();
    for f in r
        .errors
        .iter()
        .filter_map(|e| e.0.clone())
        .chain(r.cases.iter().map(|c| c.file.clone()))
    {
        if !files.contains(&f) {
            files.push(f);
        }
    }
    let mut out = Vec::new();
    // Errors of the run itself, with no file.
    for (i, (f, _)) in r.errors.iter().enumerate() {
        if f.is_none() {
            out.push(Row {
                depth: 0,
                label: "The run did not start its tests".into(),
                outcome: Some(Outcome::Failed),
                millis: None,
                chosen: Some(Chosen::Error(i)),
                path: None,
                place: None,
            });
        }
    }
    for file in files {
        let cases: Vec<(usize, &TestCase)> = r.cases.iter().enumerate().filter(|(_, c)| c.file == file).collect();
        let error = r.errors.iter().position(|e| e.0.as_ref() == Some(&file));
        let mut outcome = error.map(|_| Outcome::Failed);
        for (_, c) in &cases {
            outcome = worse(outcome, c.outcome);
        }
        let shown: Vec<&(usize, &TestCase)> = cases
            .iter()
            .filter(|(_, c)| !(hide && c.outcome == Outcome::Passed))
            .collect();
        if hide && shown.is_empty() && error.is_none() {
            continue;
        }
        out.push(Row {
            depth: 0,
            label: file.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            outcome,
            millis: None,
            chosen: error.map(Chosen::Error),
            path: Some(file.clone()),
            place: Some((file.clone(), 0)),
        });
        let mut open: Vec<String> = Vec::new();
        for (i, c) in shown {
            // Close the groups it is not in, and open the ones it is.
            let same = open.iter().zip(&c.groups).take_while(|(a, b)| a == b).count();
            open.truncate(same);
            for g in &c.groups[same..] {
                open.push(g.clone());
                let inside: Vec<&TestCase> = cases
                    .iter()
                    .map(|(_, c)| *c)
                    .filter(|c| c.groups.starts_with(&open))
                    .collect();
                let mut o = None;
                for c in &inside {
                    o = worse(o, c.outcome);
                }
                out.push(Row {
                    depth: open.len(),
                    label: g.clone(),
                    outcome: o,
                    millis: None,
                    chosen: None,
                    path: None,
                    place: inside.first().map(|c| (c.file.clone(), c.line.unwrap_or(0))),
                });
            }
            // Playwright runs a test once in each browser: they are told apart.
            let label = if c.project.is_empty() {
                c.name.clone()
            } else {
                format!("{}  [{}]", c.name, c.project)
            };
            out.push(Row {
                depth: open.len() + 1,
                label,
                outcome: Some(c.outcome),
                millis: c.millis,
                chosen: Some(Chosen::Case(*i)),
                path: None,
                place: Some(tests::place(c)),
            });
        }
    }
    out
}

fn message_of(ide: &Ide, c: Chosen) -> Option<String> {
    let r = ide.tests.report.as_ref()?;
    match c {
        Chosen::Case(i) => r.cases.get(i).map(|c| c.message.trim().to_string()),
        Chosen::Error(i) => r.errors.get(i).map(|e| e.1.trim().to_string()),
    }
}

/// The run's own output, in the Run window.
fn output(ide: &mut Ide) {
    let Some(name) = ide.tests.config.as_ref().map(|c| c.name.clone()) else {
        return;
    };
    if let Some(i) = ide.runs.list.iter().position(|r| r.config.name == name) {
        ide.runs.active = i;
        ide.show_window("run");
    }
}
