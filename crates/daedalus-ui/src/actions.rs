//! What the platform itself can do, with IntelliJ's shortcuts.

use daedalus_platform::ext::{DebugCommand, Step};
use daedalus_platform::syntax::Syntaxes;
use daedalus_platform::text::{Buffer, Caret, Carets, ops, ops::Rules};

use crate::dialogs::{self, Search, Tab};
use crate::editor::Editor;
use crate::ext::Action;
use crate::ide::{Ide, Tone};
use crate::{code, debug, run};

fn has_project(i: &Ide) -> bool {
    i.project.is_some()
}

fn has_git(i: &Ide) -> bool {
    i.git.is_some()
}

fn in_editor(id: &str, name: &str, menu: &'static str, keys: &'static str, f: fn(&mut Editor, &Syntaxes)) -> Action {
    Action::new(id, name, menu, keys, move |i| {
        let s = i.syntaxes.clone();
        if let Some(e) = i.editor_mut() {
            f(e, &s);
        }
    })
    .editor()
}

fn edit(
    id: &str,
    name: &str,
    menu: &'static str,
    keys: &'static str,
    f: fn(&mut Buffer, &mut Carets, &Rules),
) -> Action {
    Action::new(id, name, menu, keys, move |i| {
        let s = i.syntaxes.clone();
        if let Some(e) = i.editor_mut() {
            e.edit(&s, f);
        }
    })
    .editor()
}

fn a(id: &str, name: &str, menu: &'static str, keys: &'static str, run: impl Fn(&mut Ide) + 'static) -> Action {
    Action::new(id, name, menu, keys, run)
}

pub fn all() -> Vec<Action> {
    let search = |tab: Tab| {
        move |i: &mut Ide| {
            // Symbols are asked anew each time: the code may have changed since.
            crate::code::forget_symbols(i);
            i.dialogs.push(Box::new(Search::new(tab, i)));
        }
    };
    let mut out = vec![
        // File
        a("new-project", "New Project…", "File", "", |i| {
            i.dialogs.push(Box::new(dialogs::NewProject::new(i)))
        })
        .icon("add"),
        a("open", "Open…", "File", "Ctrl+Shift+O", |i| {
            i.dialogs.push(Box::new(dialogs::Folder::open(i)))
        })
        .icon("folder-open"),
        a("plugins", "Plugins…", "Tools", "", |i| {
            i.dialogs.push(Box::<crate::plugins::Plugins>::default())
        })
        .icon("plugin"),
        a("clone", "Clone Repository…", "File", "", |i| {
            i.dialogs.push(Box::new(dialogs::CloneRepo::new(i)))
        })
        .icon("branch"),
        a("new-file", "New File…", "File", "Alt+Insert", |i| {
            dialogs::new_file(i, None, false)
        })
        .when(has_project),
        a("close-project", "Close Project", "File", "", |i| {
            i.close_project();
        })
        .when(has_project),
        a("save", "-Save", "File", "Ctrl+S", Ide::save).when(has_project),
        a("save-all", "Save All", "File", "Ctrl+Shift+S", Ide::save_all).when(has_project),
        a("reload", "Reload All from Disk", "File", "Ctrl+Alt+Y", |i| {
            i.reload_changed();
            i.files_changed();
        })
        .icon("refresh")
        .when(has_project),
        a("settings", "-Settings…", "File", "Ctrl+Alt+S", |i| {
            i.dialogs.push(Box::new(dialogs::Settings::page("")))
        })
        .icon("settings"),
        a("quit", "-Exit", "File", "", |i| i.quit = true),
        // Edit
        in_editor("undo", "Undo", "Edit", "Ctrl+Z", |e, s| e.undo(s, false)),
        in_editor("redo", "Redo", "Edit", "Ctrl+Shift+Z Ctrl+Y", |e, s| e.undo(s, true)),
        in_editor("find", "-Find…", "Edit", "Ctrl+F", |e, _| e.open_find(false)).icon("search"),
        in_editor("replace", "Replace…", "Edit", "Ctrl+R", |e, _| e.open_find(true)),
        in_editor("find-next", "Find Next", "Edit", "F3", |e, _| e.find_next(false)),
        in_editor("find-previous", "Find Previous", "Edit", "Shift+F3", |e, _| {
            e.find_next(true)
        }),
        a(
            "find-in-files",
            "Find in Files…",
            "Edit",
            "Ctrl+Shift+F",
            search(Tab::Text),
        )
        .when(has_project),
        in_editor("select-all", "-Select All", "Edit", "Ctrl+A", |e, _| {
            let n = e.buffer.rope().len_chars();
            e.moves(|_, c| *c = Carets::one(Caret::select(0, n)));
            e.reveal = false;
        }),
        in_editor("grow", "Extend Selection", "Edit", "Ctrl+W", |e, _| e.grow(false)),
        in_editor("shrink", "Shrink Selection", "Edit", "Ctrl+Shift+W", |e, _| {
            e.grow(true)
        }),
        in_editor("next-same", "Add Next Occurrence", "Edit", "Alt+J", |e, _| {
            e.moves(ops::add_next_occurrence)
        }),
        in_editor("caret-above", "Add Caret Above", "Edit", "Ctrl+Alt+ArrowUp", |e, _| {
            e.moves(|b, c| ops::add_caret(b, c, false))
        }),
        in_editor(
            "caret-below",
            "Add Caret Below",
            "Edit",
            "Ctrl+Alt+ArrowDown",
            |e, _| e.moves(|b, c| ops::add_caret(b, c, true)),
        ),
        // Code
        a("complete", "Complete Code", "Code", "Ctrl+Space", |i| {
            with_editor(i, |i, e| code::complete(i, e, None))
        })
        .editor(),
        a("quick-doc", "Quick Documentation", "Code", "Ctrl+Q", code::quick_doc).editor(),
        a(
            "parameter-info",
            "Parameter Info",
            "Code",
            "Ctrl+P",
            code::parameter_info,
        )
        .editor(),
        a("fixes", "Show Fixes", "Code", "Alt+Enter", code::fixes)
            .editor()
            .icon("lightning"),
        a("rename", "Rename…", "Code", "Shift+F6", |i| {
            if let Some(name) = code::rename_name(i) {
                i.dialogs.push(Box::new(dialogs::Ask::new(
                    "Rename",
                    "New name",
                    &name,
                    "Rename",
                    code::rename,
                )));
            }
        })
        .editor(),
        a("format", "Reformat Code", "Code", "Ctrl+Alt+L", |i| {
            code::format(i, false)
        })
        .editor(),
        a("imports", "Optimize Imports", "Code", "Ctrl+Alt+O", code::imports).editor(),
        a("refactor", "Refactor This…", "Code", "Ctrl+Alt+Shift+T", code::fixes).editor(),
        in_editor("comment", "-Comment with Line Comment", "Code", "Ctrl+Slash", |e, s| {
            e.comment(false, s)
        }),
        in_editor(
            "block-comment",
            "Comment with Block Comment",
            "Code",
            "Ctrl+Shift+Slash",
            |e, s| e.comment(true, s),
        ),
        edit(
            "duplicate",
            "-Duplicate Line or Selection",
            "Code",
            "Ctrl+D",
            |b, c, _| ops::duplicate(b, c),
        ),
        edit("delete-line", "Delete Line", "Code", "", |b, c, _| {
            ops::delete_lines(b, c)
        }),
        edit("move-up", "Move Line Up", "Code", "Alt+Shift+ArrowUp", |b, c, _| {
            ops::move_lines(b, c, false)
        }),
        edit(
            "move-down",
            "Move Line Down",
            "Code",
            "Alt+Shift+ArrowDown",
            |b, c, _| ops::move_lines(b, c, true),
        ),
        edit("join", "Join Lines", "Code", "Ctrl+Shift+J", |b, c, _| {
            ops::join_lines(b, c)
        }),
        edit("case", "Toggle Case", "Code", "Ctrl+Shift+U", |b, c, _| {
            ops::toggle_case(b, c)
        }),
        in_editor("fold", "-Fold or Unfold", "Code", "Ctrl+Period", |e, _| {
            let l = e.line();
            e.toggle_fold(l);
        }),
        in_editor("fold-all", "Fold All", "Code", "Ctrl+Shift+Minus", |e, _| {
            e.fold_all(true)
        }),
        in_editor(
            "unfold-all",
            "Unfold All",
            "Code",
            "Ctrl+Shift+Plus Ctrl+Shift+Equals",
            |e, _| e.fold_all(false),
        ),
        // Navigate
        a("search", "Search Everywhere", "Navigate", "", search(Tab::All)).icon("search"),
        a(
            "find-file",
            "Go to File…",
            "Navigate",
            "Ctrl+Shift+N",
            search(Tab::Files),
        )
        .when(has_project),
        a(
            "find-symbol",
            "Go to Symbol in This File…",
            "Navigate",
            "Ctrl+F12",
            search(Tab::Symbols),
        )
        .editor(),
        a(
            "find-action",
            "Find Action…",
            "Navigate",
            "Ctrl+Shift+A",
            search(Tab::Actions),
        ),
        a(
            "find-project-symbol",
            "Go to Symbol in Project…",
            "Navigate",
            "Ctrl+Alt+Shift+N",
            search(Tab::Project),
        )
        .when(has_project),
        a("recent", "Recent Files…", "Navigate", "Ctrl+E", search(Tab::Recent)).when(has_project),
        a(
            "recent-locations",
            "Recent Locations…",
            "Navigate",
            "Ctrl+Shift+E",
            search(Tab::Locations),
        )
        .when(has_project),
        a("go-to-line", "Go to Line…", "Navigate", "Ctrl+G", |i| {
            let at = i
                .editor()
                .map(|e| e.buffer.line_col(e.carets.primary().head))
                .unwrap_or_default();
            let now = format!("{}:{}", at.0 + 1, at.1 + 1);
            i.dialogs.push(Box::new(dialogs::Ask::new(
                "Go to Line",
                "Line:column",
                &now,
                "Go",
                |i, t| {
                    let mut n = t
                        .split([':', ',', ' '])
                        .map(|n| n.trim().parse::<usize>().unwrap_or(1).max(1) - 1);
                    let (l, c) = (n.next().unwrap_or(0), n.next().unwrap_or(0));
                    i.push_place();
                    if let Some(e) = i.editor_mut() {
                        let at = e.buffer.pos(l, c);
                        e.go_to(at);
                    }
                    i.focus_editor = true;
                },
            )));
        })
        .editor(),
        a(
            "definition",
            "-Go to Declaration",
            "Navigate",
            "Ctrl+B F12",
            code::definition,
        )
        .editor(),
        a(
            "implementation",
            "Go to Implementation",
            "Navigate",
            "Ctrl+Alt+B",
            code::implementation,
        )
        .editor(),
        a(
            "type-definition",
            "Go to Type Declaration",
            "Navigate",
            "Ctrl+Shift+B",
            code::type_definition,
        )
        .editor(),
        a("usages", "Find Usages", "Navigate", "Alt+F7", code::usages).editor(),
        a("back", "-Back", "Navigate", "Ctrl+Alt+ArrowLeft", |i| i.go_back(false)).when(has_project),
        a(
            "last-edit",
            "Last Edit Location",
            "Navigate",
            "Ctrl+Shift+Backspace",
            |i| {
                i.go_to_last_edit();
            },
        )
        .when(|i| i.last_edit.is_some()),
        a("forward", "Forward", "Navigate", "Ctrl+Alt+ArrowRight", |i| {
            i.go_back(true)
        })
        .when(has_project),
        in_editor("next-problem", "-Next Problem", "Navigate", "F2", |e, _| {
            e.next_problem(false)
        }),
        in_editor(
            "previous-problem",
            "Previous Problem",
            "Navigate",
            "Shift+F2",
            |e, _| e.next_problem(true),
        ),
        in_editor(
            "next-change",
            "Next Change",
            "Navigate",
            "Ctrl+Alt+Shift+ArrowDown",
            |e, _| e.next_hunk(false),
        ),
        in_editor(
            "previous-change",
            "Previous Change",
            "Navigate",
            "Ctrl+Alt+Shift+ArrowUp",
            |e, _| e.next_hunk(true),
        ),
        a("bookmark", "-Toggle Bookmark", "Navigate", "F11", Ide::toggle_bookmark)
            .editor()
            .icon("bookmark"),
        a("locate", "Show in Project", "Navigate", "Alt+F1", |i| {
            i.reveal = i.active_path();
            i.show_window("project");
        })
        .when(|i| i.active_path().is_some())
        .icon("target"),
        // View
        a("next-tab", "Next Tab", "View", "Alt+ArrowRight Ctrl+Tab", |i| {
            step_tab(i, 1)
        })
        .when(has_project),
        a(
            "previous-tab",
            "Previous Tab",
            "View",
            "Alt+ArrowLeft Ctrl+Shift+Tab",
            |i| step_tab(i, -1),
        )
        .when(has_project),
        a("close-tab", "Close Tab", "View", "Ctrl+F4", |i| i.close_tab(i.active)).when(|i| !i.tabs.is_empty()),
        a(
            "reopen-tab",
            "Reopen Closed Tab",
            "View",
            "Ctrl+Shift+T",
            Ide::reopen_closed,
        )
        .when(|i| !i.closed.is_empty()),
        a("zen", "Toggle Zen Mode", "View", "", |i| i.set_zen(!i.zen)).icon("zen"),
        a("sticky-lines", "Show or Hide Sticky Lines", "View", "", |i| {
            i.settings.sticky_lines = !i.settings.sticky_lines;
            i.save_settings();
        })
        .icon("sticky"),
        a("soft-wrap", "Soft-Wrap This File", "View", "", |i| {
            let all = i.settings.soft_wrap;
            if let Some(e) = i.editor_mut() {
                e.wrap = Some(!e.wrap.unwrap_or(all));
            }
        })
        .when(|i| i.editor().is_some()),
        a("whitespace", "Show or Hide Whitespaces", "View", "", |i| {
            i.settings.show_whitespace = !i.settings.show_whitespace;
            i.save_settings();
        }),
        a(
            "problems-at-line-end",
            "Show or Hide Problems at Line End",
            "View",
            "",
            |i| {
                i.settings.problems_at_line_end = !i.settings.problems_at_line_end;
                i.save_settings();
            },
        ),
        a("split-right", "Split Right", "View", "", |i| i.split(false)).when(|i| !i.tabs.is_empty()),
        a("split-down", "Split Down", "View", "", |i| i.split(true)).when(|i| !i.tabs.is_empty()),
        a(
            "move-to-other-pane",
            "Move to Opposite Group",
            "View",
            "",
            Ide::move_to_other_pane,
        )
        .when(|i| i.tabs.len() > 1),
        a("unsplit", "Unsplit", "View", "", Ide::unsplit).when(|i| i.split.is_some()),
        // Alt+Tab, WebStorm's key for it, is taken by the desktop on Linux.
        a("other-pane", "Go to Next Splitter", "View", "", |i| {
            if let Some(o) = i.shown_in(1 - i.focused_pane()) {
                i.active = o;
                i.settle_views();
                i.focus_editor = true;
            }
        })
        .when(|i| i.split.is_some()),
        a("pin-tab", "Pin or Unpin Tab", "View", "", |i| i.toggle_pin(i.active))
            .when(|i| !i.tabs.is_empty())
            .icon("pin"),
        a("hide-windows", "Hide All Tool Windows", "View", "Ctrl+Shift+F12", |i| {
            let l = &mut i.layout;
            let any = !(l.left.is_empty() && l.right.is_empty() && l.bottom.is_empty());
            (l.left, l.right, l.bottom) = (if any { "" } else { "project" }, "", "");
            i.focus_editor = true;
        })
        .when(has_project),
        a("hide-window", "Hide Tool Window", "View", "Shift+Escape", |i| {
            let l = &mut i.layout;
            for slot in [&mut l.bottom, &mut l.right, &mut l.left] {
                if !slot.is_empty() {
                    *slot = "";
                    break;
                }
            }
            i.focus_editor = true;
        })
        .when(has_project),
        a("zoom-in", "-Zoom In", "View", "Ctrl+Plus Ctrl+Equals", |i| zoom(i, 0.1)),
        a("zoom-out", "Zoom Out", "View", "Ctrl+Minus", |i| zoom(i, -0.1)),
        a("zoom-reset", "Normal Size", "View", "Ctrl+0", |i| {
            i.settings.zoom = 1.0;
            i.apply_look();
            i.save_settings();
        }),
        a("theme", "Switch Between Dark and Light", "View", "", |i| {
            i.settings.theme = if crate::theme::theme().ui.dark { "light" } else { "dark" }.into();
            i.apply_look();
            i.save_settings();
        }),
        // Run
        a("run", "Run", "Run", "Shift+F10", |i| run::start_selected(i, false))
            .when(has_project)
            .icon("play"),
        a("debug", "Debug", "Run", "Shift+F9", |i| run::start_selected(i, true))
            .when(|i| i.runs.current().is_some_and(|c| run::can_debug(i, c)))
            .icon("bug"),
        a("run-file", "Run This File", "Run", "Ctrl+Shift+F10", |i| {
            let found = i.active_path().and_then(|p| i.runs.for_file(&p, i));
            if let Some(c) = found {
                run::start_temporary(i, c, false);
            }
        })
        .when(|i| i.active_path().is_some_and(|p| i.runs.for_file(&p, i).is_some())),
        a("debug-file", "Debug This File", "Run", "Ctrl+Shift+F9", |i| {
            let found = i.active_path().and_then(|p| i.runs.for_file(&p, i));
            if let Some(c) = found {
                run::start_temporary(i, c, true);
            }
        })
        .when(|i| {
            let found = i.active_path().and_then(|p| i.runs.for_file(&p, i));
            found.is_some_and(|c| run::can_debug(i, &c))
        }),
        a("stop", "Stop", "Run", "Ctrl+F2", |i| {
            // The run in view if it goes on, else the chosen configuration.
            match i.runs.list.get(i.runs.active).filter(|r| r.console.running()) {
                Some(r) => {
                    let id = r.console.id;
                    i.runs.stop_run(id);
                }
                None => {
                    let name = i.runs.selected.clone();
                    i.runs.stop(&name);
                }
            }
        })
        .when(|i| i.runs.any())
        .icon("stop-square"),
        a("save-run", "Save Configuration", "Run", "", |i| {
            let Some(name) = i.runs.current().filter(|c| c.temporary).map(|c| c.name.clone()) else {
                return;
            };
            i.runs.temporary.retain(|t| t.name != name);
            for c in i.runs.configs.iter_mut().filter(|c| c.name == name) {
                c.temporary = false;
            }
            let all = i.runs.configs.clone();
            match i.project.as_ref().map(|p| p.save_runs(&all)) {
                Some(Err(e)) => i.note(Tone::Error, "The configuration was not saved", &e),
                _ => i.note(
                    Tone::Info,
                    &format!("'{name}' is saved"),
                    "It is in .daedalus/run.toml, to share with the project.",
                ),
            }
        })
        .when(|i| i.runs.current().is_some_and(|c| c.temporary)),
        a("edit-runs", "Edit Configurations…", "Run", "", |i| {
            i.dialogs.push(Box::new(dialogs::RunConfigs::new(i)))
        })
        .when(has_project),
        a("breakpoint", "-Toggle Breakpoint", "Run", "Ctrl+F8", |i| {
            if let Some((p, l)) = i.editor().map(|e| (e.path.clone(), e.line())) {
                i.debug.toggle(&p, l);
            }
        })
        .editor()
        .when(|i| i.editor().is_some() && i.registry.run_types.iter().any(|t| t.debugs())),
        a("step-over", "Step Over", "Run", "F8", |i| {
            i.debug.send(DebugCommand::Step(Step::Over))
        })
        .when(|i| i.debug.paused()),
        a("step-into", "Step Into", "Run", "F7", |i| {
            i.debug.send(DebugCommand::Step(Step::Into))
        })
        .when(|i| i.debug.paused()),
        a("step-out", "Step Out", "Run", "Shift+F8", |i| {
            i.debug.send(DebugCommand::Step(Step::Out))
        })
        .when(|i| i.debug.paused()),
        a("resume", "Resume Program", "Run", "F9", |i| {
            i.debug.send(DebugCommand::Resume)
        })
        .when(|i| i.debug.paused()),
        a("show-line", "Show Execution Point", "Run", "Alt+F10", debug::show_frame).when(|i| i.debug.paused()),
        // Git
        a("commit", "Commit…", "Git", "Ctrl+K", |i| i.show_window("commit"))
            .when(has_git)
            .icon("commit"),
        a("push", "Push", "Git", "Ctrl+Shift+K", |i| {
            let up: Option<(bool, String)> = i.git.as_ref().map(|g| (g.upstream, g.branch.clone()));
            match up {
                Some((true, _)) => i.git_run(&["push"], "Pushed"),
                Some((false, b)) => i.git_run(&["push", "-u", "origin", &b], "Pushed"),
                None => {}
            }
        })
        .when(has_git),
        a("pull", "Pull", "Git", "Ctrl+T", |i| {
            i.git_run(&["pull", "--ff"], "Up to date with the server")
        })
        .when(has_git),
        a("fetch", "Fetch", "Git", "", |i| {
            i.git_run(&["fetch", "--all", "--prune"], "Fetched")
        })
        .when(has_git),
        a("branch", "-New Branch…", "Git", "", |i| {
            i.dialogs.push(Box::new(dialogs::Ask::new(
                "New Branch",
                "Name",
                "",
                "Create",
                |i, name| {
                    i.git_run(&["switch", "-c", name], &format!("Now on {name}"));
                },
            )));
        })
        .when(has_git)
        .icon("branch"),
        a("diff", "Show Changes of This File", "Git", "", |i| {
            let shown = i
                .editor()
                .and_then(|e| Some((e.path.clone(), e.head.clone()??, e.buffer.rope().to_string())));
            if let Some((p, old, new)) = shown {
                let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
                i.show_diff(
                    &format!("{name} (changes)"),
                    &p,
                    &old,
                    &new,
                    "Last commit",
                    "Your version",
                );
            }
        })
        .when(|i| i.editor().is_some_and(|e| matches!(e.head, Some(Some(_)))))
        .icon("diff"),
        a("local-history", "Local History…", "Git", "Alt+Shift+H", |i| {
            if let Some(p) = i.editor().map(|e| e.path.clone()) {
                i.dialogs.push(Box::new(dialogs::History::new(i, &p)));
            }
        })
        .when(|i| i.editor().is_some())
        .icon("clock"),
        a("stash", "-Stash Changes", "Git", "", |i| {
            i.git_run(&["stash", "push", "--include-untracked"], "The changes are put aside")
        })
        .when(has_git),
        a("unstash", "Bring Back Stashed Changes", "Git", "", |i| {
            i.git_run(&["stash", "pop"], "The changes are back")
        })
        .when(has_git),
        a("git-init", "Create Git Repository", "Git", "", |i| {
            let Some(root) = i.project.as_ref().map(|p| p.root.clone()) else {
                return;
            };
            let env = i.env.clone();
            i.jobs.run(
                move || daedalus_platform::git::run(&env, &root, &["init", "-b", "main"]),
                |i, r| {
                    if let Err(e) = r {
                        i.note(crate::ide::Tone::Error, "No repository was made", &e);
                    }
                    i.files_changed();
                },
            );
        })
        .when(|i| i.project.is_some() && i.git.is_none()),
        // Help
        a("shortcuts", "Keyboard Shortcuts", "Help", "", |i| {
            i.dialogs.push(Box::new(dialogs::Settings::page("Keymap")))
        })
        .icon("keyboard"),
        a("setup", "Run Setup Again…", "Help", "", |i| {
            let setup = crate::setup::Setup::new(i);
            i.dialogs.push(Box::new(setup));
        }),
        a(
            "check-updates",
            "Check for Updates…",
            "Help",
            "",
            crate::updates::check_now,
        ),
        a("about", "About", "Help", "", |i| {
            i.dialogs.push(Box::new(dialogs::About))
        }),
    ];
    // Closing with Ctrl+W is what every other program does, but this is
    // "Extend Selection" here, as in IntelliJ.
    out.shrink_to_fit();
    out
}

/// Runs `f` with the editor taken out of its tab.
pub fn with_editor(ide: &mut Ide, f: impl FnOnce(&mut Ide, &mut Editor)) {
    use crate::ide::Content;
    let at = ide.active;
    let Some(t) = ide.tabs.get_mut(at) else { return };
    let id = t.id;
    let mut content = std::mem::replace(&mut t.content, Content::Away);
    if let Content::Editor(e) = &mut content {
        f(ide, e);
    }
    if let Some(t) = ide.tabs.iter_mut().find(|t| t.id == id) {
        t.content = content;
    }
}

fn step_tab(i: &mut Ide, by: isize) {
    let n = i.tabs.len() as isize;
    if n > 0 {
        i.active = (i.active as isize + by).rem_euclid(n) as usize;
        i.focus_editor = true;
    }
}

fn zoom(i: &mut Ide, by: f32) {
    i.settings.zoom = ((i.settings.zoom + by) * 10.0).round().clamp(6.0, 25.0) / 10.0;
    i.apply_look();
    i.save_settings();
}
