//! One file being edited: its text, carets, colours and marks.

mod view;
pub mod wrap;

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Instant, SystemTime};

use daedalus_platform::ext::{Language, Registry};
use daedalus_platform::git::{self, Hunk, LineMark};
use daedalus_platform::lsp::{self, Diagnostic, InlayHint, Severity, Signature};
use daedalus_platform::project;
use daedalus_platform::syntax::{Item, Syntax, Syntaxes, Token};
use daedalus_platform::text::ops::{self, Rules};
use daedalus_platform::text::search::{Options, find_all};
use daedalus_platform::text::{Buffer, Caret, Carets, Edit, EditKind};
use egui::{Vec2, vec2};

pub use view::show;

/// The bar for finding and replacing in this file.
#[derive(Default)]
pub struct Find {
    pub open: bool,
    pub replacing: bool,
    pub what: String,
    pub with: String,
    pub options: Options,
    pub focus: bool,
    hits: Vec<Range<usize>>,
    key: Option<(u64, String, Options)>,
}

/// The list of completions at the caret.
#[derive(Default)]
pub struct Completing {
    /// Where the typed word begins.
    pub start: usize,
    pub items: Vec<lsp::Completion>,
    /// Indexes into `items` that fit what is typed, best first.
    pub shown: Vec<usize>,
    pub at: usize,
    pub incomplete: bool,
    /// Answers to an older question are not mixed in.
    pub round: u64,
    /// Only words of the file, because no server had an answer.
    pub guessed: bool,
    /// Documentation of the chosen item, by its label.
    pub docs: Option<(String, String)>,
}

/// What the mouse rests on, or the word Quick Documentation was asked for.
#[derive(Default)]
pub struct Hover {
    pub pos: usize,
    pub since: Option<Instant>,
    pub asked: bool,
    pub text: String,
    /// Asked for with the keyboard (Quick Documentation): stays until the caret
    /// leaves the word or Escape is pressed, wherever the mouse is.
    pub pinned: bool,
    /// The picture the place names, shown with the rest.
    pub picture: Option<PathBuf>,
}

/// The colours of some bytes, for one version of the text.
type Colored = (u64, Range<usize>, Vec<(Range<usize>, Token)>);

pub struct Editor {
    pub path: PathBuf,
    pub buffer: Buffer,
    pub carets: Carets,
    pub language: Option<Arc<Language>>,
    pub syntax: Option<Syntax>,
    pub rules: Rules,
    pub scroll: Vec2,
    /// The scroll drawn last, on whole pixels, and the exact one it was rounded from:
    /// the next frame goes on from the exact one, so slow scrolling is not lost.
    pub drawn: Option<(Vec2, Vec2)>,
    scroll_to: Option<Vec2>,
    /// Show the caret; in the middle if it is far away.
    pub reveal: bool,
    pub folded: BTreeSet<usize>,
    folds: BTreeMap<usize, usize>,
    pub outline: Vec<Item>,
    structure_version: Option<u64>,
    pub changed_at: Instant,
    pub disk_time: Option<SystemTime>,
    /// The file in the last commit; the outer `None` means not read yet.
    pub head: Option<Option<String>>,
    pub hunks: Vec<Hunk>,
    marks: BTreeMap<usize, LineMark>,
    pub marks_version: Option<u64>,
    /// By language server.
    pub problems: BTreeMap<&'static str, Vec<Diagnostic>>,
    pub hints: Vec<InlayHint>,
    pub hints_for: Option<(u64, usize)>,
    /// The version of the text the hints in `hints` were given for.
    pub hints_of: u64,
    /// The kinds of hints they were asked for (see `code::hint_mask`).
    pub hints_mask: u8,
    /// A live template being filled in: Tab goes to its next place.
    pub stops: Option<Stops>,
    /// The indentation `.editorconfig` or the file says; else Settings' Code Style.
    pub indent_decided: Option<String>,
    pub colors: Vec<lsp::ColorAt>,
    pub colors_for: Option<u64>,
    /// Places that change together (a tag's name and its closing tag's), in letters,
    /// for a version of the text; typing in one writes the same in the others.
    pub linked: Option<(u64, Vec<Range<usize>>)>,
    /// The tests written in the file, for a version of it, with run marks beside them.
    pub test_marks: Option<(u64, Vec<daedalus_platform::ext::TestMark>)>,
    /// Whether the file is one of tests a plugin can run, told by its name.
    pub testable: Option<bool>,
    /// The version and caret the places were last asked for.
    pub linked_for: Option<(u64, usize)>,
    /// The plugins' colour finders, set before lines are laid out: a line whose
    /// colour has a swatch in the gutter needs no box beside the colour too.
    pub color_finders: Vec<crate::ext::ColorFinder>,
    /// Who wrote each line of the last commit; the outer `None` means not read.
    pub blame: Option<Option<Vec<git::Blame>>>,
    pub find: Find,
    pub completing: Option<Completing>,
    pub signature: Option<Signature>,
    pub hover: Hover,
    pub fixes: Option<Vec<(String, serde_json::Value)>>,
    pub fix_at: usize,
    /// A character was typed; code completion looks at it.
    pub typed: Option<char>,
    /// Lines that moved: from which line on, and by how many.
    pub shifts: Vec<(usize, isize)>,
    grown: Vec<Caret>,
    tokens: Option<Colored>,
    blink: Instant,
    pub visible: Range<usize>,
    /// Soft wrap of this file: `None` follows the setting.
    pub wrap: Option<bool>,
    /// Where the lines are on screen; made again when text, folds or width change.
    rows: Option<Arc<wrap::Rows>>,
    /// The line at the top of the view and how far into it the view is scrolled, in
    /// points, as last drawn.
    top: (usize, f32),
    /// A top line to scroll to once the rows are made again.
    keep_top: Option<(usize, f32)>,
    /// Which view of the file this is: 0, or the tab of a second view in a split.
    pub view: u64,
}

/// What one view of a file has of its own when the file is shown in both panes of
/// a split: the carets, where it is scrolled to, and what is open over the text.
/// The text, folds and problems are the file's, shared by both.
#[derive(Default)]
pub struct View {
    id: u64,
    carets: Carets,
    scroll: Vec2,
    drawn: Option<(Vec2, Vec2)>,
    scroll_to: Option<Vec2>,
    reveal: bool,
    visible: Range<usize>,
    rows: Option<Arc<wrap::Rows>>,
    top: (usize, f32),
    hover: Hover,
    completing: Option<Completing>,
    signature: Option<Signature>,
    fixes: Option<Vec<(String, serde_json::Value)>>,
    grown: Vec<Caret>,
    wrap: Option<bool>,
    find: Find,
    /// The version of the text when it was put away, and where its top line began.
    seen: Option<(u64, usize)>,
}

impl View {
    /// What the mouse rests on in this view, for a reply that comes while it is put away.
    pub fn hover_mut(&mut self) -> &mut Hover {
        &mut self.hover
    }

    /// A second view of `ed`, at the same place, known by `id`.
    pub fn of(ed: &Editor, id: u64) -> Self {
        Self {
            id,
            carets: ed.carets.clone(),
            scroll: ed.scroll,
            wrap: ed.wrap,
            ..Self::default()
        }
    }
}

impl Editor {
    /// Puts `v` in place of this editor's own view, and its own into `v`. The
    /// text may have changed while the view was away: its carets are kept in it.
    pub fn swap_view(&mut self, v: &mut View) {
        use std::mem::swap;
        let seen = v.seen.take();
        swap(&mut self.view, &mut v.id);
        swap(&mut self.carets, &mut v.carets);
        swap(&mut self.scroll, &mut v.scroll);
        swap(&mut self.drawn, &mut v.drawn);
        swap(&mut self.scroll_to, &mut v.scroll_to);
        swap(&mut self.reveal, &mut v.reveal);
        swap(&mut self.visible, &mut v.visible);
        swap(&mut self.rows, &mut v.rows);
        swap(&mut self.top, &mut v.top);
        swap(&mut self.hover, &mut v.hover);
        swap(&mut self.completing, &mut v.completing);
        swap(&mut self.signature, &mut v.signature);
        swap(&mut self.fixes, &mut v.fixes);
        swap(&mut self.grown, &mut v.grown);
        swap(&mut self.wrap, &mut v.wrap);
        swap(&mut self.find, &mut v.find);
        // The view put away remembers the text it saw.
        let top = v.top.0.min(self.buffer.len_lines().saturating_sub(1));
        v.seen = Some((self.buffer.version(), self.buffer.rope().line_to_char(top)));
        // The view coming back follows what was written in the other one meanwhile:
        // its carets stay with their text, and so does its top line.
        if let Some((version, top_at)) = seen {
            let b = &self.buffer;
            if let Some(now) = b.follow(version, top_at) {
                let line = b.rope().char_to_line(now.min(b.rope().len_chars()));
                // Put back by the rows made again, as many rows as each line has now.
                if line != self.top.0 {
                    self.keep_top = Some((line, self.top.1));
                }
            }
            let follow = |p: usize| b.follow(version, p).unwrap_or(p);
            self.carets.map(|c| Caret {
                anchor: follow(c.anchor),
                head: follow(c.head),
                goal: c.goal,
            });
            self.rows = None;
        }
        self.carets.clamp(self.buffer.rope().len_chars());
    }
}

/// Where a line is after `by` lines came or went at `from`.
pub fn move_line(line: &mut usize, from: usize, by: isize) {
    if *line >= from {
        *line = (*line as isize + by).max(from.saturating_sub(1) as isize) as usize;
    }
}

/// One level of indentation as `.editorconfig` says, or as the file already does it;
/// `None` when neither says.
fn decided_indent(text: &str, path: &Path) -> Option<String> {
    if let Some(i) = daedalus_platform::editorconfig::style_of(path).indent() {
        return Some(i);
    }
    let mut two = 0;
    let mut four = 0;
    for l in text.lines().take(400) {
        if l.starts_with('\t') {
            return Some("\t".into());
        }
        let n = l.len() - l.trim_start_matches(' ').len();
        if n == 2 || n == 6 {
            two += 1;
        } else if n == 4 {
            four += 1;
        }
    }
    match (two, four) {
        (0, 0) => None,
        (0, _) => Some("    ".into()),
        _ => Some("  ".into()),
    }
}

/// The language's own indentation, for a file that does not say.
fn language_indent(language: Option<&Arc<Language>>) -> String {
    match language.map(|l| l.indent) {
        Some(0) => "\t".into(),
        Some(n) => " ".repeat(n),
        None => "    ".into(),
    }
}

/// Spaces or tabs, as the file already does it.
#[cfg(test)]
fn indent_of(text: &str, language: Option<&Arc<Language>>) -> String {
    let mut two = 0;
    let mut four = 0;
    for l in text.lines().take(400) {
        if l.starts_with('\t') {
            return "\t".into();
        }
        let n = l.len() - l.trim_start_matches(' ').len();
        if n == 2 || n == 6 {
            two += 1;
        } else if n == 4 {
            four += 1;
        }
    }
    match (two, four) {
        (0, 0) => match language.map(|l| l.indent) {
            Some(0) => "\t".into(),
            Some(n) => " ".repeat(n),
            None => "    ".into(),
        },
        (0, _) => "    ".into(),
        _ => "  ".into(),
    }
}

/// The places of a live template still to fill in, in letters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stops {
    /// Each place, with every range its name stands at, in order.
    pub fields: Vec<Vec<Range<usize>>>,
    /// The place being filled in.
    pub at: usize,
    /// Where the caret goes after the last place.
    pub end: Option<usize>,
}

impl Stops {
    /// The places after an edit made in every range of the one being filled in at
    /// once (one caret in each), which changed the text by `delta` letters; `None` when
    /// the edit was anywhere else.
    fn follow(mut self, carets: &Carets, delta: isize) -> Option<Self> {
        let now = self.fields.get(self.at)?.clone();
        let n = now.len() as isize;
        if carets.count() as isize != n || delta % n != 0 {
            return None;
        }
        let d = delta / n;
        let moved = |p: usize, k: usize| (p as isize + d * k as isize).max(0) as usize;
        // How many ranges of the place being filled stand before a position.
        let before = |p: usize| now.iter().filter(|r| r.start < p).count();
        for (f, field) in self.fields.iter_mut().enumerate() {
            for (j, r) in field.iter_mut().enumerate() {
                *r = if f == self.at {
                    moved(r.start, j)..moved(r.end, j + 1)
                } else {
                    let k = before(r.start);
                    moved(r.start, k)..moved(r.end, k)
                };
                if r.end < r.start {
                    return None;
                }
            }
        }
        self.end = self.end.map(|e| moved(e, before(e + 1)));
        let inside = carets.iter().all(|c| {
            self.fields[self.at]
                .iter()
                .any(|r| r.start <= c.head && c.head <= r.end)
        });
        inside.then_some(self)
    }
}

fn rules(text: &str, path: &Path, language: Option<&Arc<Language>>) -> Rules {
    let mut r = Rules {
        indent: decided_indent(text, path).unwrap_or_else(|| language_indent(language)),
        ..Rules::default()
    };
    if let Some(l) = language {
        r.line_comment = l.line_comment.map(str::to_string);
        r.block_comment = l.block_comment.map(|(a, b)| (a.to_string(), b.to_string()));
        r.opens = l.opens;
        if !l.pairs.is_empty() {
            r.pairs = l.pairs.to_vec();
        }
    }
    r
}

impl Editor {
    pub fn new(path: &Path, text: &str, registry: &Registry, syntaxes: &Syntaxes) -> Self {
        let buffer = Buffer::new(text);
        let language = registry.language_of(path).cloned();
        let syntax = language.as_ref().and_then(|l| syntaxes.parse(l.id, &buffer));
        Self {
            path: path.to_path_buf(),
            rules: rules(text, path, language.as_ref()),
            indent_decided: decided_indent(text, path),
            buffer,
            carets: Carets::default(),
            language,
            syntax,
            scroll: Vec2::ZERO,
            drawn: None,
            scroll_to: None,
            reveal: false,
            folded: BTreeSet::new(),
            folds: BTreeMap::new(),
            outline: Vec::new(),
            structure_version: None,
            changed_at: Instant::now(),
            disk_time: project::modified(path),
            head: None,
            hunks: Vec::new(),
            marks: BTreeMap::new(),
            marks_version: None,
            problems: BTreeMap::new(),
            hints: Vec::new(),
            hints_for: None,
            hints_of: 0,
            hints_mask: 0b111,
            stops: None,
            colors: Vec::new(),
            colors_for: None,
            linked: None,
            linked_for: None,
            test_marks: None,
            testable: None,
            color_finders: Vec::new(),
            blame: None,
            find: Find::default(),
            completing: None,
            signature: None,
            hover: Hover::default(),
            fixes: None,
            fix_at: 0,
            typed: None,
            shifts: Vec::new(),
            grown: Vec::new(),
            tokens: None,
            blink: Instant::now(),
            visible: 0..0,
            wrap: None,
            rows: None,
            top: (0, 0.0),
            keep_top: None,
            view: 0,
        }
    }

    pub fn renamed(&mut self, path: &Path, registry: &Registry, syntaxes: &Syntaxes) {
        self.path = path.to_path_buf();
        self.language = registry.language_of(path).cloned();
        let text = self.buffer.rope().to_string();
        self.rules = rules(&text, path, self.language.as_ref());
        self.indent_decided = decided_indent(&text, path);
        self.syntax = self.language.as_ref().and_then(|l| syntaxes.parse(l.id, &self.buffer));
        self.head = None;
        self.blame = None;
        self.tokens = None;
        self.structure_version = None;
        self.problems.clear();
    }

    /// The caret's line, from 0.
    pub fn line(&self) -> usize {
        self.buffer.line_col(self.carets.primary().head).0
    }

    pub fn go_to(&mut self, pos: usize) {
        self.carets = Carets::one(Caret::at(pos.min(self.buffer.rope().len_chars())));
        self.show_caret();
    }

    pub fn show_caret(&mut self) {
        self.reveal = true;
        self.blink = Instant::now();
        self.unfold_carets();
    }

    /// Runs an editing command, then lets everything else follow the text.
    pub fn edit(&mut self, syntaxes: &Syntaxes, f: impl FnOnce(&mut Buffer, &mut Carets, &Rules)) {
        let before = self.buffer.version();
        let letters = self.buffer.rope().len_chars();
        f(&mut self.buffer, &mut self.carets, &self.rules);
        if self.buffer.version() != before {
            let delta = self.buffer.rope().len_chars() as isize - letters as isize;
            self.stops = self.stops.take().and_then(|s| s.follow(&self.carets, delta));
            self.linked = self.mirror(before, letters);
            self.follow(syntaxes);
        }
        self.grown.clear();
        self.show_caret();
    }

    /// After an edit inside one of the linked places, the same name in the others; gives
    /// the places as they are now, or `None` when the edit was not inside one.
    fn mirror(&mut self, before: u64, letters: usize) -> Option<(u64, Vec<Range<usize>>)> {
        let (version, places) = self.linked.take()?;
        if version != before || self.carets.iter().count() > 1 {
            return None;
        }
        let [c] = self.buffer.changes() else { return None };
        let rope = self.buffer.rope();
        let start = rope.byte_to_char(c.start_byte);
        let new_end = rope.byte_to_char(c.new_end_byte);
        let by = rope.len_chars() as isize - letters as isize;
        let old_end = (new_end as isize - by) as usize;
        let i = places.iter().position(|r| r.start <= start && old_end <= r.end)?;
        let end = (places[i].end as isize + by).max(places[i].start as isize) as usize;
        let name = self.buffer.slice(places[i].start..end);
        if !linkable(&name) {
            return None;
        }
        // The others where they are now: those after the edit moved with it.
        let edits = places
            .iter()
            .enumerate()
            .filter(|(j, _)| *j != i)
            .map(|(_, r)| {
                let r = if r.start >= places[i].end {
                    (r.start as isize + by) as usize..(r.end as isize + by) as usize
                } else {
                    r.clone()
                };
                Edit::new(r, name.clone())
            })
            .collect();
        self.buffer.apply_with_last(edits, &mut self.carets);
        Some((self.buffer.version(), renamed(&places, name.chars().count())))
    }

    /// Moves carets: no change of the text.
    pub fn moves(&mut self, f: impl FnOnce(&Buffer, &mut Carets)) {
        f(&self.buffer, &mut self.carets);
        self.completing = None;
        self.signature = None;
        self.fixes = None;
        self.grown.clear();
        self.buffer.break_undo();
        self.show_caret();
    }

    fn follow(&mut self, syntaxes: &Syntaxes) {
        let changes = self.buffer.take_changes();
        if let Some(s) = &mut self.syntax {
            s.update(syntaxes, self.buffer.rope(), &changes);
        }
        // Marks below an edit move with their lines.
        for c in &changes {
            let by = c.new_end.0 as isize - c.old_end.0 as isize;
            if by == 0 {
                continue;
            }
            // With the caret at its beginning, the line itself moves too.
            let from = c.start.0 + usize::from(c.start.1 > 0 || by < 0);
            self.shifts.push((from, by));
            let shift = |l: &mut usize| move_line(l, from, by);
            for d in self.problems.values_mut().flatten() {
                shift(&mut d.range.start.line);
                shift(&mut d.range.end.line);
            }
            for h in &mut self.hints {
                shift(&mut h.pos.line);
            }
            for c in &mut self.colors {
                shift(&mut c.pos.line);
            }
            self.folded = self
                .folded
                .iter()
                .map(|l| {
                    let mut l = *l;
                    shift(&mut l);
                    l
                })
                .collect();
            self.folds = std::mem::take(&mut self.folds)
                .into_iter()
                .map(|(mut a, mut b)| {
                    shift(&mut a);
                    shift(&mut b);
                    (a, b)
                })
                .collect();
        }
        // Hints on the edited line would jump about.
        let line = self.line();
        self.hints.retain(|h| h.pos.line != line);
        self.colors.retain(|c| c.pos.line != line);
        self.changed_at = Instant::now();
        self.fixes = None;
        self.hover = Hover::default();
    }

    pub fn undo(&mut self, syntaxes: &Syntaxes, redo: bool) {
        self.completing = None;
        self.edit(syntaxes, |b, c, _| {
            if redo {
                b.redo(c)
            } else {
                b.undo(c)
            };
        });
    }

    pub fn set_text(&mut self, text: &str, syntaxes: &Syntaxes) {
        let scroll = self.scroll;
        self.edit(syntaxes, |b, c, _| b.set_text(text, c));
        self.reveal = false;
        self.scroll = scroll;
    }

    pub fn apply(&mut self, edits: &[lsp::TextEdit], syntaxes: &Syntaxes) {
        let edits = lsp::to_edits(&self.buffer, edits);
        let place = self.buffer.line_col(self.carets.primary().head);
        let whole = edits.len() == 1 && edits[0].range.len() + 1 >= self.buffer.rope().len_chars();
        if whole {
            let text = edits[0].text.clone();
            self.set_text(&text, syntaxes);
            return;
        }
        self.edit(syntaxes, |b, c, _| {
            b.apply(edits, c, EditKind::Other);
        });
        if self.carets.count() == 1 && self.line().abs_diff(place.0) > 200 {
            self.go_to(self.buffer.pos(place.0, place.1));
        }
    }

    pub fn tidy_for_save(&mut self, trim: bool, newline: bool, syntaxes: &Syntaxes) {
        let (reveal, blink) = (self.reveal, self.blink);
        self.edit(syntaxes, |b, c, _| ops::tidy_for_save(b, c, trim, newline));
        (self.reveal, self.blink) = (reveal, blink);
    }

    /// Typing, with what the language adds by itself.
    pub fn type_text(&mut self, text: &str, syntaxes: &Syntaxes) {
        self.edit(syntaxes, |b, c, r| ops::type_text(b, c, text, r));
        let mut chars = text.chars();
        if let (Some(ch), None) = (chars.next(), chars.next()) {
            self.typed = Some(ch);
            if self.carets.count() == 1 {
                let head = self.carets.primary().head;
                let lang = self.language_at(head);
                if let Some(f) = lang.and_then(|l| l.on_type)
                    && let Some(add) = f(&self.buffer.slice(0..head), ch)
                {
                    // Behind the caret, or with it where "|" stands.
                    let to = add.find('|').map_or(0, |i| add[..i].chars().count());
                    let add = add.replacen('|', "", 1);
                    self.edit(syntaxes, |b, c, _| {
                        b.apply(vec![Edit::new(head..head, add)], c, EditKind::Typing);
                        *c = Carets::one(Caret::at(head + to));
                    });
                }
            }
        }
    }

    /// Brackets, quotes and Home as the settings say, for every language.
    pub fn follow_settings(&mut self, s: &daedalus_platform::settings::Settings) {
        let base = self
            .language
            .as_ref()
            .filter(|l| !l.pairs.is_empty())
            .map_or_else(|| Rules::default().pairs, |l| l.pairs.to_vec());
        self.rules.pairs = base
            .into_iter()
            .filter(|(open, close)| if open == close { s.pair_quotes } else { s.pair_brackets })
            .collect();
        self.rules.surround = s.surround_selection;
        self.rules.indent = self.indent_decided.clone().unwrap_or_else(|| match s.indent.as_str() {
            "tab" => "\t".into(),
            n => n
                .parse::<usize>()
                .ok()
                .filter(|n| (1..=16).contains(n))
                .map_or_else(|| language_indent(self.language.as_ref()), |n| " ".repeat(n)),
        });
    }

    /// After `.editorconfig` changed: the indentation as it says now.
    pub fn read_style_again(&mut self) {
        let text = self.buffer.rope().to_string();
        self.indent_decided = decided_indent(&text, &self.path);
        if let Some(i) = &self.indent_decided {
            self.rules.indent.clone_from(i);
        }
    }

    /// Tab after a live template's abbreviation: the template, with its first place
    /// to fill in selected. The abbreviation is the word before the caret.
    pub fn expand_template(&mut self, syntaxes: &Syntaxes, templates: &[daedalus_platform::ext::LiveTemplate]) -> bool {
        let c = self.carets.primary();
        if self.carets.count() > 1 || c.has_selection() {
            return false;
        }
        let Some((abbr, start)) = self.word_before(c.head) else {
            return false;
        };
        let language = self.language_at(c.head).map(|l| l.id);
        let Some(t) = templates.iter().find(|t| t.abbr == abbr && t.works_in(language)) else {
            return false;
        };
        let (line, _) = self.buffer.line_col(start);
        let lead: String = self
            .buffer
            .line_text(line)
            .chars()
            .take_while(|c| c.is_whitespace())
            .collect();
        let shaped = daedalus_platform::ext::LiveTemplate {
            text: t
                .text
                .replace('\t', &self.rules.indent)
                .replace('\n', &format!("\n{lead}")),
            ..t.clone()
        };
        let (text, places, end) = shaped.expand();
        let len = text.chars().count();
        let shift = |r: &Range<usize>| r.start + start..r.end + start;
        let fields: Vec<Vec<Range<usize>>> = places.iter().map(|f| f.iter().map(shift).collect()).collect();
        let end = end.map(|e| e + start);
        let head = c.head;
        self.edit(syntaxes, |b, c, _| {
            b.apply(vec![Edit::new(start..head, text)], c, EditKind::Other);
            *c = Carets::one(Caret::at(end.unwrap_or(start + len)));
        });
        if !fields.is_empty() {
            self.stops = Some(Stops { fields, at: 0, end });
            self.select_stop();
        }
        true
    }

    /// The abbreviation before a position: letters, digits and `_`, after the start
    /// of the line, a blank or a sign that cannot end a name.
    fn word_before(&self, head: usize) -> Option<(String, usize)> {
        let (line, col) = self.buffer.line_col(head);
        let before: Vec<char> = self.buffer.line_text(line).chars().take(col).collect();
        let n = before
            .iter()
            .rev()
            .take_while(|c| c.is_alphanumeric() || **c == '_')
            .count();
        if n == 0 {
            return None;
        }
        let prev = before.len().checked_sub(n + 1).map(|i| before[i]);
        if prev.is_some_and(|p| p == '.' || p == '$' || p == '#' || p == '-' || p == '@') {
            return None;
        }
        Some((before[before.len() - n..].iter().collect(), head - n))
    }

    fn select_stop(&mut self) {
        let Some(s) = &self.stops else { return };
        let Some(field) = s.fields.get(s.at) else { return };
        self.carets = Carets::many(field.iter().map(|r| Caret::select(r.start, r.end)).collect());
        self.show_caret();
    }

    /// Tab or Shift+Tab while a template is filled in: its next or previous place;
    /// after the last, the caret goes to its end. `false` when none is filled in.
    pub fn next_stop(&mut self, back: bool) -> bool {
        let Some(s) = self.stops.as_mut() else { return false };
        if back {
            s.at = s.at.saturating_sub(1);
        } else if s.at + 1 < s.fields.len() {
            s.at += 1;
        } else {
            let last = s.fields.last().and_then(|f| f.last()).map_or(0, |r| r.end);
            let to = s.end.unwrap_or(last);
            self.stops = None;
            self.carets = Carets::one(Caret::at(to.min(self.buffer.rope().len_chars())));
            self.show_caret();
            return true;
        }
        self.select_stop();
        true
    }

    /// Tab: an abbreviation if there is one before the caret.
    pub fn expand(&mut self, syntaxes: &Syntaxes) -> bool {
        let c = self.carets.primary();
        if self.carets.count() > 1 || c.has_selection() {
            return false;
        }
        let Some(f) = self.language_at(c.head).and_then(|l| l.expand) else {
            return false;
        };
        let (line, col) = self.buffer.line_col(c.head);
        let before: String = self.buffer.line_text(line).chars().take(col).collect();
        let Some((n, text)) = f(&before) else { return false };
        let lead: String = before.chars().take_while(|c| c.is_whitespace()).collect();
        let text = text
            .replace('\t', &self.rules.indent)
            .replace('\n', &format!("\n{lead}"));
        let at = text.find('|').map(|i| text[..i].chars().count());
        let text = text.replacen('|', "", 1);
        let start = c.head - n;
        let end = start + at.unwrap_or(text.chars().count());
        self.edit(syntaxes, |b, c, _| {
            b.apply(vec![Edit::new(start..start + n, text)], c, EditKind::Other);
            *c = Carets::one(Caret::at(end));
        });
        true
    }

    pub fn language_at(&self, pos: usize) -> Option<Arc<Language>> {
        let byte = self.buffer.rope().char_to_byte(pos.min(self.buffer.rope().len_chars()));
        self.syntax
            .as_ref()
            .and_then(|s| s.language_at(byte).cloned())
            .or(self.language.clone())
    }

    /// Comments with the signs of the language at the caret.
    pub fn comment(&mut self, block: bool, syntaxes: &Syntaxes) {
        let (line, _) = self.buffer.line_col(self.carets.primary().range().start);
        let at = ops::line_indent(&self.buffer, line);
        let mut r = self.rules.clone();
        if let Some(l) = self.language_at(at) {
            r.line_comment = l.line_comment.map(str::to_string);
            r.block_comment = l.block_comment.map(|(a, b)| (a.to_string(), b.to_string()));
        }
        self.edit(syntaxes, |b, c, _| {
            if block {
                ops::toggle_block_comment(b, c, &r)
            } else {
                ops::toggle_line_comment(b, c, &r)
            }
        });
    }

    /// Ctrl+W and back.
    pub fn grow(&mut self, back: bool) {
        if back {
            if let Some(c) = self.grown.pop() {
                self.carets = Carets::one(c);
            }
            return;
        }
        let c = self.carets.primary();
        let word = ops::word_at(&self.buffer, c.head);
        let next = if !c.has_selection() && !word.is_empty() {
            Some(word)
        } else {
            self.syntax.as_ref().and_then(|s| s.grow(self.buffer.rope(), c.range()))
        };
        let next = next.unwrap_or(0..self.buffer.rope().len_chars());
        self.grown.push(c);
        self.carets = Carets::one(Caret::select(next.start, next.end));
        self.show_caret();
        self.reveal = false;
    }

    // ---- structure, folds and marks -----------------------------------------

    /// Brings what is slower than a frame up to date, once typing rests.
    fn refresh(&mut self) {
        let v = self.buffer.version();
        let rests = self.changed_at.elapsed().as_millis() > 180;
        if self.structure_version != Some(v) && (rests || self.structure_version.is_none()) {
            self.structure_version = Some(v);
            if let Some(s) = &self.syntax {
                self.outline = s.outline(self.buffer.rope());
                self.folds = s.folds().into_iter().collect();
                let folds = &self.folds;
                self.folded.retain(|l| folds.contains_key(l));
            } else {
                self.outline.clear();
                self.folds.clear();
                self.folded.clear();
            }
        }
        if self.marks_version != Some(v)
            && (rests || self.marks_version.is_none())
            && let Some(head) = &self.head
        {
            self.marks_version = Some(v);
            self.hunks = head
                .as_ref()
                .map(|h| git::hunks(h, &self.buffer.rope().to_string()))
                .unwrap_or_default();
            self.marks = git::marks(&self.hunks);
        }
    }

    /// The hidden line ranges, in order and never nested.
    fn hidden(&self) -> Vec<Range<usize>> {
        let mut out: Vec<Range<usize>> = Vec::new();
        for l in &self.folded {
            if let Some(end) = self.folds.get(l)
                && out.last().is_none_or(|o| *l >= o.end)
            {
                out.push(l + 1..end + 1);
            }
        }
        out
    }

    fn unfold_carets(&mut self) {
        let lines: Vec<usize> = self.carets.iter().map(|c| self.buffer.line_col(c.head).0).collect();
        let folds = &self.folds;
        self.folded.retain(|l| {
            let end = folds.get(l).copied().unwrap_or(*l);
            !lines.iter().any(|c| c > l && *c <= end)
        });
    }

    pub fn toggle_fold(&mut self, line: usize) {
        // The nearest fold around the line.
        let found = self
            .folds
            .iter()
            .rev()
            .find(|(a, b)| **a <= line && line <= **b)
            .map(|f| *f.0);
        if let Some(l) = found
            && !self.folded.remove(&l)
        {
            self.folded.insert(l);
            let c = self.line();
            if self.folds.get(&l).is_some_and(|e| c > l && c <= *e) {
                self.carets = Carets::one(Caret::at(self.buffer.pos(l, usize::MAX)));
            }
        }
    }

    pub fn fold_all(&mut self, fold: bool) {
        if fold {
            self.folded = self.folds.keys().copied().collect();
            let line = self.line();
            if let Some(h) = self.hidden().into_iter().find(|h| h.contains(&line)) {
                self.carets = Carets::one(Caret::at(self.buffer.pos(h.start - 1, 0)));
            }
        } else {
            self.folded.clear();
        }
        self.reveal = true;
    }

    /// Who wrote the caret's line, if the last commit has it.
    pub fn author(&self) -> Option<&git::Blame> {
        let old = git::old_line(&self.hunks, self.line())?;
        self.blame.as_ref()?.as_ref()?.get(old)
    }

    /// The change around a line, with the text it replaced.
    pub fn hunk_at(&self, line: usize) -> Option<(Hunk, String)> {
        let h = self
            .hunks
            .iter()
            .find(|h| h.new.contains(&line) || (h.new.is_empty() && h.new.start == line))?;
        let old = self.head.as_ref()?.as_ref()?;
        let text: Vec<&str> = old.split('\n').skip(h.old.start).take(h.old.len()).collect();
        Some((h.clone(), text.join("\n")))
    }

    pub fn revert_hunk(&mut self, line: usize, syntaxes: &Syntaxes) {
        let Some((h, old)) = self.hunk_at(line) else { return };
        let b = &self.buffer;
        let start = b.pos(h.new.start, 0);
        let past = h.new.end >= b.len_lines();
        let end = if past {
            b.rope().len_chars()
        } else {
            b.pos(h.new.end, 0)
        };
        let mut text = old;
        if !h.old.is_empty() && !past {
            text.push('\n');
        }
        self.edit(syntaxes, |b, c, _| {
            b.apply(vec![Edit::new(start..end, text)], c, EditKind::Other);
        });
    }

    pub fn next_hunk(&mut self, back: bool) {
        let line = self.line();
        let starts = self.hunks.iter().map(|h| h.new.start);
        let to = if back {
            starts.rev().find(|s| *s < line)
        } else {
            starts.into_iter().find(|s| *s > line)
        };
        if let Some(l) = to {
            self.go_to(self.buffer.pos(l, 0));
        }
    }

    // ---- problems -----------------------------------------------------------

    pub fn all_problems(&self) -> impl Iterator<Item = &Diagnostic> {
        self.problems.values().flatten()
    }

    /// Errors, warnings.
    pub fn problem_count(&self) -> (usize, usize) {
        let n = |s: Severity| self.all_problems().filter(|d| d.severity == s).count();
        (n(Severity::Error), n(Severity::Warning))
    }

    pub fn problems_at(&self, pos: usize) -> Vec<&Diagnostic> {
        let mut out: Vec<&Diagnostic> = self
            .all_problems()
            .filter(|d| {
                let (s, e) = (d.range.start.at(&self.buffer), d.range.end.at(&self.buffer));
                s <= pos && pos <= e.max(s)
            })
            .collect();
        out.sort_by_key(|d| d.severity);
        out
    }

    pub fn next_problem(&mut self, back: bool) {
        let here = self.carets.primary().head;
        let mut all: Vec<usize> = self
            .all_problems()
            .filter(|d| d.severity <= Severity::Warning)
            .map(|d| d.range.start.at(&self.buffer))
            .collect();
        all.sort_unstable();
        let next = if back {
            all.iter().rev().find(|p| **p < here).or(all.last())
        } else {
            all.iter().find(|p| **p > here).or(all.first())
        };
        if let Some(p) = next.copied() {
            self.go_to(p);
        }
    }

    // ---- finding ------------------------------------------------------------

    pub fn open_find(&mut self, replace: bool) {
        let c = self.carets.primary();
        let picked = self.buffer.slice(c.range());
        if !picked.is_empty() && !picked.contains('\n') {
            self.find.what = picked;
        }
        self.find.open = true;
        self.find.replacing = replace;
        self.find.focus = true;
    }

    fn update_find(&mut self) {
        if !self.find.open {
            return;
        }
        let key = (self.buffer.version(), self.find.what.clone(), self.find.options);
        if self.find.key.as_ref() != Some(&key) {
            let rope = self.buffer.rope();
            let text = rope.to_string();
            self.find.hits = find_all(&text, &self.find.what, self.find.options, 20_000)
                .into_iter()
                .map(|r| rope.byte_to_char(r.start)..rope.byte_to_char(r.end))
                .collect();
            self.find.key = Some(key);
        }
    }

    pub fn find_next(&mut self, back: bool) {
        self.update_find();
        let c = self.carets.primary().range();
        let hits = &self.find.hits;
        let next = if back {
            hits.iter().rev().find(|h| h.end <= c.start).or(hits.last())
        } else {
            let from = if c.is_empty() { c.start } else { c.end };
            hits.iter().find(|h| h.start >= from).or(hits.first())
        };
        if let Some(h) = next.cloned() {
            self.carets = Carets::one(Caret::select(h.start, h.end));
            self.show_caret();
        }
    }

    pub fn replace_one(&mut self, syntaxes: &Syntaxes) {
        self.update_find();
        let c = self.carets.primary().range();
        if self.find.hits.contains(&c) {
            let with = self.find.with.clone();
            self.edit(syntaxes, |b, carets, _| ops::insert(b, carets, &with, EditKind::Other));
        }
        self.find_next(false);
    }

    pub fn replace_all(&mut self, syntaxes: &Syntaxes) -> usize {
        self.update_find();
        let with = self.find.with.clone();
        let edits: Vec<Edit> = self
            .find
            .hits
            .iter()
            .map(|h| Edit::new(h.clone(), with.clone()))
            .collect();
        let n = edits.len();
        self.edit(syntaxes, |b, c, _| {
            b.apply(edits, c, EditKind::Other);
        });
        n
    }

    pub fn page(&self) -> usize {
        self.visible.len().saturating_sub(2).max(1)
    }

    pub fn scroll_lines(&mut self, n: f32, row: f32) {
        self.scroll += vec2(0.0, n * row);
    }
}

/// A name that may be written in every linked place: no blanks or markup signs.
fn linkable(name: &str) -> bool {
    !name.chars().any(|c| c.is_whitespace() || "<>/=\"'{}".contains(c))
}

/// The places after each was given a name `len` letters long.
fn renamed(places: &[Range<usize>], len: usize) -> Vec<Range<usize>> {
    let mut by = 0isize;
    places
        .iter()
        .map(|r| {
            let start = (r.start as isize + by) as usize;
            by += len as isize - r.len() as isize;
            start..start + len
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn linked_places_move_with_their_new_names() {
        // <div>…</div>: "div" at 1..4 and 12..15, renamed "section".
        assert_eq!(super::renamed(&[1..4, 12..15], 7), vec![1..8, 16..23]);
        assert!(super::linkable("my-element"));
        assert!(!super::linkable("div class"));
        assert!(!super::linkable("a>"));
    }
    use super::*;

    fn editor(text: &str) -> (Editor, Syntaxes) {
        let r = Registry::default();
        let s = Syntaxes::new(&r);
        (Editor::new(Path::new("/x.txt"), text, &r, &s), s)
    }

    #[test]
    fn problems_move_with_their_lines() {
        let (mut e, s) = editor("a\nb\nc\n");
        let at = |l| lsp::Pos { line: l, unit: 0 };
        let d = Diagnostic {
            range: at(2)..at(2),
            severity: Severity::Error,
            message: "x".into(),
            source: String::new(),
            code: String::new(),
            unused: false,
            raw: serde_json::Value::Null,
        };
        e.problems.insert("t", vec![d]);
        e.go_to(0);
        e.edit(&s, ops::newline);
        assert_eq!(e.problems["t"][0].range.start.line, 3);
        e.undo(&s, false);
        assert_eq!(e.problems["t"][0].range.start.line, 2);
    }

    #[test]
    fn a_changed_block_can_be_put_back() {
        let (mut e, s) = editor("a\nX\nY\nc\n");
        e.head = Some(Some("a\nb\nc\n".into()));
        e.refresh();
        assert_eq!(e.hunk_at(1).map(|h| h.1), Some("b".into()));
        e.revert_hunk(1, &s);
        assert_eq!(e.buffer.rope().to_string(), "a\nb\nc\n");
        let (mut e, s) = editor("a\nc\n");
        e.head = Some(Some("a\nb\nc\n".into()));
        e.refresh();
        e.revert_hunk(1, &s);
        assert_eq!(e.buffer.rope().to_string(), "a\nb\nc\n");
    }

    #[test]
    fn replacing_goes_through_the_file() {
        let (mut e, s) = editor("one two one");
        e.find.open = true;
        e.find.what = "one".into();
        e.find.with = "1".into();
        e.find_next(false);
        assert_eq!(e.carets.primary().range(), 0..3);
        e.replace_one(&s);
        assert_eq!(e.buffer.rope().to_string(), "1 two one");
        assert_eq!(e.replace_all(&s), 1);
        assert_eq!(e.buffer.rope().to_string(), "1 two 1");
    }

    #[test]
    fn indentation_is_taken_from_the_file() {
        assert_eq!(indent_of("a {\n  b\n}", None), "  ");
        assert_eq!(indent_of("a {\n    b\n}", None), "    ");
        assert_eq!(indent_of("a {\n\tb\n}", None), "\t");
    }
}
