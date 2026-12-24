//! Editing and moving, for every caret at once.

use std::ops::Range;

use crate::{Buffer, Caret, Carets, Edit, EditKind};

/// What a language says about writing it.
#[derive(Clone, Debug)]
pub struct Rules {
    /// One level: spaces or a tab.
    pub indent: String,
    pub line_comment: Option<String>,
    pub block_comment: Option<(String, String)>,
    /// Closed on their own when typed.
    pub pairs: Vec<(char, char)>,
    /// Does a new line after this text go one level deeper? Brackets always do.
    pub opens: Option<fn(line: &str) -> bool>,
    /// A bracket or quote typed over a selection goes around it.
    pub surround: bool,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            indent: "    ".into(),
            line_comment: None,
            block_comment: None,
            opens: None,
            pairs: vec![('(', ')'), ('[', ']'), ('{', '}'), ('"', '"'), ('\'', '\'')],
            surround: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Left,
    Right,
    WordLeft,
    WordRight,
    Up(usize),
    Down(usize),
    LineStart,
    /// The very start of the line, whatever is there.
    LineFirst,
    LineEnd,
    DocStart,
    DocEnd,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Space,
    Word,
    Other,
}

fn class(c: char) -> Class {
    if c.is_whitespace() {
        Class::Space
    } else if c.is_alphanumeric() || c == '_' || c == '$' {
        Class::Word
    } else {
        Class::Other
    }
}

fn char_at(b: &Buffer, i: usize) -> Option<char> {
    b.rope().get_char(i)
}

fn before(b: &Buffer, i: usize) -> Option<char> {
    i.checked_sub(1).and_then(|i| char_at(b, i))
}

pub fn word_left(b: &Buffer, mut i: usize) -> usize {
    if before(b, i) == Some('\n') {
        return i - 1;
    }
    while before(b, i).is_some_and(|c| c != '\n' && class(c) == Class::Space) {
        i -= 1;
    }
    let Some(kind) = before(b, i).filter(|c| *c != '\n').map(class) else {
        return i;
    };
    while before(b, i).is_some_and(|c| class(c) == kind && c != '\n') {
        i -= 1;
    }
    i
}

pub fn word_right(b: &Buffer, mut i: usize) -> usize {
    if char_at(b, i) == Some('\n') {
        return i + 1;
    }
    if let Some(kind) = char_at(b, i).map(class).filter(|k| *k != Class::Space) {
        while char_at(b, i).is_some_and(|c| class(c) == kind) {
            i += 1;
        }
    }
    while char_at(b, i).is_some_and(|c| c != '\n' && class(c) == Class::Space) {
        i += 1;
    }
    i
}

/// The word that touches `pos`; empty if there is none.
pub fn word_at(b: &Buffer, pos: usize) -> Range<usize> {
    let (mut s, mut e) = (pos, pos);
    while before(b, s).is_some_and(|c| class(c) == Class::Word) {
        s -= 1;
    }
    while char_at(b, e).is_some_and(|c| class(c) == Class::Word) {
        e += 1;
    }
    s..e
}

/// The first character of the line that is not blank.
pub fn line_indent(b: &Buffer, line: usize) -> usize {
    let start = b.pos(line, 0);
    let end = start + b.line_len(line);
    (start..end)
        .find(|&i| char_at(b, i).is_some_and(|c| !c.is_whitespace()))
        .unwrap_or(end)
}

pub fn move_carets(b: &Buffer, carets: &mut Carets, m: Motion, extend: bool) {
    let last = b.rope().len_chars();
    carets.map(|c| {
        let r = c.range();
        // Leaving a selection with an arrow goes to its edge.
        if !extend && c.has_selection() {
            match m {
                Motion::Left => return Caret::at(r.start),
                Motion::Right => return Caret::at(r.end),
                _ => {}
            }
        }
        let (line, col) = b.line_col(c.head);
        let mut goal = None;
        let head = match m {
            Motion::Left => c.head.saturating_sub(1),
            Motion::Right => (c.head + 1).min(last),
            Motion::WordLeft => word_left(b, c.head),
            Motion::WordRight => word_right(b, c.head),
            Motion::Up(n) => {
                let want = c.goal.unwrap_or(col);
                goal = Some(want);
                if line == 0 {
                    0
                } else {
                    b.pos(line.saturating_sub(n), want)
                }
            }
            Motion::Down(n) => {
                let want = c.goal.unwrap_or(col);
                goal = Some(want);
                if line + 1 >= b.len_lines() {
                    last
                } else {
                    b.pos(line + n, want)
                }
            }
            Motion::LineStart => {
                let (first, text) = (b.pos(line, 0), line_indent(b, line));
                if c.head == text { first } else { text }
            }
            Motion::LineFirst => b.pos(line, 0),
            Motion::LineEnd => b.pos(line, usize::MAX),
            Motion::DocStart => 0,
            Motion::DocEnd => last,
        };
        Caret {
            anchor: if extend { c.anchor } else { head },
            head,
            goal,
        }
    });
}

/// Text typed on the keyboard: closes brackets, steps over a closing one,
/// and wraps a selection.
pub fn type_text(b: &mut Buffer, carets: &mut Carets, text: &str, rules: &Rules) {
    let mut one = text.chars();
    let (Some(ch), None) = (one.next(), one.next()) else {
        return insert(b, carets, text, EditKind::Other);
    };
    let pair = rules.pairs.iter().copied().find(|p| p.0 == ch);
    if let Some((open, close)) = pair {
        if rules.surround && carets.iter().all(Caret::has_selection) {
            let old: Vec<Caret> = carets.iter().copied().collect();
            let edits = old
                .iter()
                .map(|c| Edit::new(c.range(), format!("{open}{}{close}", b.slice(c.range()))))
                .collect();
            let places = b.apply(edits, carets, EditKind::Other);
            *carets = Carets::many(
                places
                    .into_iter()
                    .map(|p| Caret::select(p.start + 1, p.end - 1))
                    .collect(),
            );
            return;
        }
        let quote = open == close;
        let closes = carets.iter().all(|c| {
            let next = char_at(b, c.head);
            let room = next.is_none_or(|n| n.is_whitespace() || ")]}>,;:".contains(n));
            let fresh = !quote || before(b, c.range().start).is_none_or(|p| class(p) != Class::Word && p != open);
            room && fresh && !c.has_selection()
        });
        if closes && !(quote && carets.iter().all(|c| char_at(b, c.head) == Some(ch))) {
            insert(b, carets, &format!("{open}{close}"), EditKind::Typing);
            carets.map(|c| Caret::at(c.head - 1));
            return;
        }
    }
    let closing = rules.pairs.iter().any(|p| p.1 == ch);
    if closing
        && carets
            .iter()
            .all(|c| !c.has_selection() && char_at(b, c.head) == Some(ch))
    {
        carets.map(|c| Caret::at(c.head + 1));
        return;
    }
    // A closing bracket on an empty line goes back one level.
    if closing && ")]}".contains(ch) && carets.count() == 1 {
        let c = carets.primary();
        let (line, col) = b.line_col(c.head);
        let lead = b.line_text(line);
        if !c.has_selection() && col > 0 && lead.trim().is_empty() && lead.ends_with(&rules.indent) {
            let from = c.head - rules.indent.chars().count();
            b.apply(vec![Edit::new(from..c.head, ch.to_string())], carets, EditKind::Typing);
            return;
        }
    }
    insert(b, carets, text, EditKind::Typing);
}

/// Replaces every selection by `text`.
pub fn insert(b: &mut Buffer, carets: &mut Carets, text: &str, kind: EditKind) {
    let edits = carets.iter().map(|c| Edit::new(c.range(), text)).collect();
    let places = b.apply(edits, carets, kind);
    if !places.is_empty() {
        *carets = Carets::many(places.into_iter().map(|p| Caret::at(p.end)).collect());
    }
}

/// Pasting as many lines as there are carets gives each its own.
pub fn paste(b: &mut Buffer, carets: &mut Carets, text: &str) {
    let text = text.replace("\r\n", "\n");
    let lines: Vec<&str> = text.lines().collect();
    if carets.count() > 1 && lines.len() == carets.count() {
        let edits = carets
            .iter()
            .zip(&lines)
            .map(|(c, l)| Edit::new(c.range(), *l))
            .collect();
        let places = b.apply(edits, carets, EditKind::Other);
        *carets = Carets::many(places.into_iter().map(|p| Caret::at(p.end)).collect());
    } else if carets.count() == 1 && !carets.primary().has_selection() && text.ends_with('\n') {
        // Whole lines go above the caret's line.
        let (line, col) = b.line_col(carets.primary().head);
        let at = b.pos(line, 0);
        let n = text.chars().count();
        b.apply(vec![Edit::new(at..at, text)], carets, EditKind::Other);
        *carets = Carets::one(Caret::at(at + n + col));
    } else {
        insert(b, carets, &text, EditKind::Other);
    }
}

pub fn newline(b: &mut Buffer, carets: &mut Carets, rules: &Rules) {
    let mut inside = Vec::new();
    let edits: Vec<Edit> = carets
        .iter()
        .map(|c| {
            let r = c.range();
            let (line, col) = b.line_col(r.start);
            let text = b.line_text(line);
            let lead: String = text.chars().take(col).take_while(|c| c.is_whitespace()).collect();
            let prev = text.chars().take(col).filter(|c| !c.is_whitespace()).last();
            let next = char_at(b, r.end);
            let opens = matches!(prev, Some('{' | '[' | '('));
            let closed = matches!(
                (prev, next),
                (Some('{'), Some('}')) | (Some('['), Some(']')) | (Some('('), Some(')'))
            );
            let tags = prev == Some('>')
                && next == Some('<')
                && char_at(b, r.end + 1) == Some('/')
                && !text.chars().take(col).collect::<String>().ends_with("/>");
            let mut out = format!("\n{lead}");
            let before: String = text.chars().take(col).collect();
            if opens || tags || rules.opens.is_some_and(|f| f(before.trim_end())) {
                out.push_str(&rules.indent);
            }
            let caret = out.chars().count();
            if closed || tags {
                out.push('\n');
                out.push_str(&lead);
            }
            inside.push(caret);
            Edit::new(r, out)
        })
        .collect();
    let places = b.apply(edits, carets, EditKind::Other);
    *carets = Carets::many(places.iter().zip(inside).map(|(p, n)| Caret::at(p.start + n)).collect());
}

fn delete_to(b: &mut Buffer, carets: &mut Carets, f: impl Fn(&Buffer, Caret) -> Range<usize>) {
    let mut edits: Vec<Edit> = Vec::new();
    for c in carets.iter() {
        let mut r = if c.has_selection() { c.range() } else { f(b, *c) };
        if let Some(last) = edits.last() {
            r.start = r.start.max(last.range.end);
            r.end = r.end.max(r.start);
        }
        edits.push(Edit::new(r, ""));
    }
    b.apply(edits, carets, EditKind::Deleting);
    carets.map(|c| Caret::at(c.head));
}

pub fn backspace(b: &mut Buffer, carets: &mut Carets, rules: &Rules) {
    delete_to(b, carets, |b, c| {
        let i = c.head;
        let pair = rules
            .pairs
            .iter()
            .any(|p| before(b, i) == Some(p.0) && char_at(b, i) == Some(p.1));
        if pair {
            return i - 1..i + 1;
        }
        // In the indentation, one level at a time.
        let (line, col) = b.line_col(i);
        let step = rules.indent.chars().count();
        let blank = b.line_text(line).chars().take(col).all(|c| c == ' ');
        if blank && col > 0 && step > 1 && !rules.indent.contains('\t') {
            return i - (((col - 1) % step) + 1)..i;
        }
        i.saturating_sub(1)..i
    });
}

pub fn delete(b: &mut Buffer, carets: &mut Carets) {
    delete_to(b, carets, |b, c| c.head..(c.head + 1).min(b.rope().len_chars()));
}

pub fn delete_word(b: &mut Buffer, carets: &mut Carets, left: bool) {
    delete_to(b, carets, |b, c| {
        if left {
            word_left(b, c.head)..c.head
        } else {
            c.head..word_right(b, c.head)
        }
    });
}

/// The lines each caret touches, joined when they meet.
pub fn line_blocks(b: &Buffer, carets: &Carets) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    for c in carets.iter() {
        let r = c.range();
        let first = b.line_col(r.start).0;
        let (mut last, col) = b.line_col(r.end);
        if c.has_selection() && col == 0 && last > first {
            last -= 1;
        }
        match out.last_mut() {
            Some(p) if first <= p.end => p.end = p.end.max(last + 1),
            _ => out.push(first..last + 1),
        }
    }
    out
}

pub fn delete_lines(b: &mut Buffer, carets: &mut Carets) {
    let (line, col) = b.line_col(carets.primary().head);
    let blocks = line_blocks(b, carets);
    let end = b.rope().len_chars();
    let edits = blocks
        .iter()
        .map(|l| {
            let mut r = b.pos(l.start, 0)..if l.end < b.len_lines() { b.pos(l.end, 0) } else { end };
            if r.end == end && r.start > 0 && l.end >= b.len_lines() {
                r.start -= 1;
            }
            Edit::new(r, "")
        })
        .collect();
    b.apply(edits, carets, EditKind::Other);
    if blocks.len() == 1 {
        *carets = Carets::one(Caret::at(b.pos(line.min(blocks[0].start), col)));
    }
}

/// Duplicates the selection, or the line without one.
pub fn duplicate(b: &mut Buffer, carets: &mut Carets) {
    let old: Vec<Caret> = carets.iter().copied().collect();
    let edits: Vec<Edit> = old
        .iter()
        .map(|c| {
            if c.has_selection() {
                let r = c.range();
                Edit::new(r.end..r.end, b.slice(r))
            } else {
                let line = b.line_col(c.head).0;
                let end = b.pos(line, usize::MAX);
                Edit::new(end..end, format!("\n{}", b.line_text(line)))
            }
        })
        .collect();
    let lens: Vec<usize> = edits.iter().map(|e| e.text.chars().count()).collect();
    b.apply(edits, carets, EditKind::Other);
    let mut moved = 0;
    let mut now = Vec::new();
    for (c, len) in old.iter().zip(lens) {
        moved += len;
        now.push(Caret::select(c.anchor + moved, c.head + moved));
    }
    *carets = Carets::many(now);
}

pub fn move_lines(b: &mut Buffer, carets: &mut Carets, down: bool) {
    let blocks = line_blocks(b, carets);
    let stuck = if down {
        blocks.last().is_none_or(|l| l.end >= b.len_lines())
    } else {
        blocks.first().is_none_or(|l| l.start == 0)
    };
    if stuck {
        return;
    }
    let mut edits = Vec::new();
    let mut shifts = Vec::new();
    for l in &blocks {
        let lines = |r: Range<usize>| r.map(|i| b.line_text(i)).collect::<Vec<_>>().join("\n");
        let (whole, text, by) = if down {
            let other = b.line_text(l.end);
            let by = other.chars().count() as isize + 1;
            (l.start..l.end + 1, format!("{other}\n{}", lines(l.clone())), by)
        } else {
            let other = b.line_text(l.start - 1);
            let by = -(other.chars().count() as isize + 1);
            (l.start - 1..l.end, format!("{}\n{other}", lines(l.clone())), by)
        };
        edits.push(Edit::new(b.pos(whole.start, 0)..b.pos(whole.end - 1, usize::MAX), text));
        shifts.push((l.clone(), by));
    }
    let now: Vec<Caret> = carets
        .iter()
        .map(|c| {
            let line = b.line_col(c.range().start).0;
            let by = shifts.iter().find(|(l, _)| l.contains(&line)).map_or(0, |s| s.1);
            Caret::select(
                (c.anchor as isize + by).max(0) as usize,
                (c.head as isize + by).max(0) as usize,
            )
        })
        .collect();
    b.apply(edits, carets, EditKind::Other);
    *carets = Carets::many(now);
    carets.clamp(b.rope().len_chars());
}

pub fn join_lines(b: &mut Buffer, carets: &mut Carets) {
    let mut edits = Vec::new();
    for l in line_blocks(b, carets) {
        for i in l.start..(l.end - 1).max(l.start + 1) {
            if i + 1 < b.len_lines() {
                let empty = b.line_len(i + 1) == line_indent(b, i + 1) - b.pos(i + 1, 0);
                edits.push(Edit::new(
                    b.pos(i, usize::MAX)..line_indent(b, i + 1),
                    if empty { "" } else { " " },
                ));
            }
        }
    }
    b.apply(edits, carets, EditKind::Other);
}

/// Tab: a level at the caret, or every selected line one level in.
pub fn indent(b: &mut Buffer, carets: &mut Carets, rules: &Rules) {
    let lines = carets.iter().any(|c| b.line_col(c.anchor).0 != b.line_col(c.head).0);
    if !lines {
        let step = rules.indent.chars().count();
        let edits = carets
            .iter()
            .map(|c| {
                let col = b.line_col(c.range().start).1;
                let text = if rules.indent == "\t" {
                    "\t".into()
                } else {
                    " ".repeat(step - col % step)
                };
                Edit::new(c.range(), text)
            })
            .collect();
        let places = b.apply(edits, carets, EditKind::Typing);
        *carets = Carets::many(places.into_iter().map(|p| Caret::at(p.end)).collect());
        return;
    }
    let edits = line_blocks(b, carets)
        .into_iter()
        .flatten()
        .filter(|&l| b.line_len(l) > 0)
        .map(|l| Edit::new(b.pos(l, 0)..b.pos(l, 0), rules.indent.clone()))
        .collect();
    b.apply(edits, carets, EditKind::Other);
}

pub fn unindent(b: &mut Buffer, carets: &mut Carets, rules: &Rules) {
    let step = rules.indent.chars().count().max(1);
    let edits = line_blocks(b, carets)
        .into_iter()
        .flatten()
        .filter_map(|l| {
            let text = b.line_text(l);
            let n = if text.starts_with('\t') {
                1
            } else {
                text.chars().take(step).take_while(|c| *c == ' ').count()
            };
            let at = b.pos(l, 0);
            (n > 0).then(|| Edit::new(at..at + n, ""))
        })
        .collect();
    b.apply(edits, carets, EditKind::Other);
}

/// Ctrl+/: comments the lines, or uncomments them if all are commented.
pub fn toggle_line_comment(b: &mut Buffer, carets: &mut Carets, rules: &Rules) {
    let (open, close) = match (&rules.line_comment, &rules.block_comment) {
        (Some(l), _) => (l.clone(), String::new()),
        (None, Some((o, c))) => (o.clone(), c.clone()),
        _ => return,
    };
    let lines: Vec<usize> = line_blocks(b, carets).into_iter().flatten().collect();
    let filled: Vec<usize> = lines
        .iter()
        .copied()
        .filter(|&l| !b.line_text(l).trim().is_empty())
        .collect();
    let single = carets.count() == 1 && !carets.primary().has_selection();
    let use_lines = if filled.is_empty() { lines } else { filled };
    let done = use_lines
        .iter()
        .all(|&l| b.line_text(l).trim_start().starts_with(&open));
    let mut edits = Vec::new();
    if done {
        for &l in &use_lines {
            let at = line_indent(b, l);
            let text = b.line_text(l);
            let rest = &text.trim_start()[open.len()..];
            let n = open.chars().count() + usize::from(rest.starts_with(' '));
            edits.push(Edit::new(at..at + n, ""));
            if !close.is_empty()
                && let Some(i) = text.trim_end().strip_suffix(&close)
            {
                let body = i.strip_suffix(' ').unwrap_or(i).chars().count();
                let s = b.pos(l, body).max(at + n);
                edits.push(Edit::new(s..b.pos(l, i.chars().count() + close.chars().count()), ""));
            }
        }
    } else {
        let col = use_lines
            .iter()
            .map(|&l| line_indent(b, l) - b.pos(l, 0))
            .min()
            .unwrap_or(0);
        for &l in &use_lines {
            let at = b.pos(l, col);
            edits.push(Edit::new(at..at, format!("{open} ")));
            if !close.is_empty() {
                let end = b.pos(l, usize::MAX);
                edits.push(Edit::new(end..end, format!(" {close}")));
            }
        }
    }
    b.apply(edits, carets, EditKind::Other);
    if single {
        move_carets(b, carets, Motion::Down(1), false);
    }
}

pub fn toggle_block_comment(b: &mut Buffer, carets: &mut Carets, rules: &Rules) {
    let Some((open, close)) = rules.block_comment.clone() else {
        return toggle_line_comment(b, carets, rules);
    };
    let edits = carets
        .iter()
        .map(|c| {
            let text = b.slice(c.range());
            let t = text.trim();
            let inner = t.strip_prefix(&open).and_then(|t| t.strip_suffix(&close));
            Edit::new(
                c.range(),
                inner.map_or_else(|| format!("{open}{text}{close}"), str::to_string),
            )
        })
        .collect();
    let places = b.apply(edits, carets, EditKind::Other);
    *carets = Carets::many(places.into_iter().map(|p| Caret::select(p.start, p.end)).collect());
}

pub fn toggle_case(b: &mut Buffer, carets: &mut Carets) {
    let old: Vec<Range<usize>> = carets
        .iter()
        .map(|c| {
            if c.has_selection() {
                c.range()
            } else {
                word_at(b, c.head)
            }
        })
        .collect();
    let edits = old
        .into_iter()
        .map(|r| {
            let t = b.slice(r.clone());
            let up = t.chars().any(char::is_lowercase);
            Edit::new(r, if up { t.to_uppercase() } else { t.to_lowercase() })
        })
        .collect();
    let places = b.apply(edits, carets, EditKind::Other);
    *carets = Carets::many(places.into_iter().map(|p| Caret::select(p.start, p.end)).collect());
}

/// What Copy takes: the selections, or the whole line without one.
pub fn copy_text(b: &Buffer, carets: &Carets) -> String {
    if carets.iter().any(Caret::has_selection) {
        let parts: Vec<String> = carets
            .iter()
            .filter(|c| c.has_selection())
            .map(|c| b.slice(c.range()))
            .collect();
        return parts.join("\n");
    }
    let mut out = String::new();
    for l in line_blocks(b, carets).into_iter().flatten() {
        out.push_str(&b.line_text(l));
        out.push('\n');
    }
    out
}

pub fn cut(b: &mut Buffer, carets: &mut Carets) -> String {
    let text = copy_text(b, carets);
    if carets.iter().any(Caret::has_selection) {
        delete_to(b, carets, |_, c| c.range());
    } else {
        delete_lines(b, carets);
    }
    text
}

/// Alt+J: selects the word, then its next occurrence as well.
pub fn add_next_occurrence(b: &Buffer, carets: &mut Carets) {
    let main = carets.primary();
    if !main.has_selection() {
        let w = word_at(b, main.head);
        if !w.is_empty() {
            *carets = Carets::one(Caret::select(w.start, w.end));
        }
        return;
    }
    let what = b.slice(main.range());
    let text = b.rope().to_string();
    let taken: Vec<Range<usize>> = carets.iter().map(Caret::range).collect();
    let o = crate::search::Options {
        case: true,
        words: false,
    };
    let all: Vec<Range<usize>> = crate::search::find_all(&text, &what, o, 10_000)
        .into_iter()
        .map(|r| b.rope().byte_to_char(r.start)..b.rope().byte_to_char(r.end))
        .filter(|r| !taken.contains(r))
        .collect();
    let next = all.iter().find(|r| r.start >= main.range().end).or_else(|| all.first());
    if let Some(r) = next {
        carets.add(Caret::select(r.start, r.end));
    }
}

/// One more caret in the line above or below.
pub fn add_caret(b: &Buffer, carets: &mut Carets, down: bool) {
    let edge = if down {
        carets.iter().next_back()
    } else {
        carets.iter().next()
    };
    let Some(c) = edge.copied() else { return };
    let (line, col) = b.line_col(c.head);
    let to = if down { line + 1 } else { line.wrapping_sub(1) };
    if to < b.len_lines() {
        let goal = c.goal.unwrap_or(col);
        let mut n = Caret::at(b.pos(to, goal));
        n.goal = Some(goal);
        carets.add(n);
    }
}

/// The bracket at the caret and its partner.
pub fn matching_bracket(b: &Buffer, pos: usize) -> Option<(usize, usize)> {
    const PAIRS: [(char, char); 3] = [('(', ')'), ('[', ']'), ('{', '}')];
    const FAR: usize = 50_000;
    for at in [Some(pos), pos.checked_sub(1)].into_iter().flatten() {
        let Some(c) = char_at(b, at) else { continue };
        for (o, e) in PAIRS {
            let mut depth = 0usize;
            if c == o {
                for (i, x) in b.rope().chars_at(at).enumerate().take(FAR) {
                    if x == o {
                        depth += 1;
                    } else if x == e {
                        depth -= 1;
                        if depth == 0 {
                            return Some((at, at + i));
                        }
                    }
                }
            } else if c == e {
                let mut chars = b.rope().chars_at(at + 1);
                for i in 0..FAR {
                    let Some(x) = chars.prev() else { break };
                    if x == e {
                        depth += 1;
                    } else if x == o {
                        depth -= 1;
                        if depth == 0 {
                            return Some((at, at - i));
                        }
                    }
                }
            }
        }
    }
    None
}

/// Trims blanks at line ends and ends the file with one line break.
pub fn tidy_for_save(b: &mut Buffer, carets: &mut Carets, trim: bool, final_newline: bool) {
    let mut edits = Vec::new();
    if trim {
        for l in 0..b.len_lines() {
            let text = b.line_text(l);
            let keep = text.trim_end().chars().count();
            let all = text.chars().count();
            if keep < all {
                edits.push(Edit::new(b.pos(l, keep)..b.pos(l, all), ""));
            }
        }
    }
    let end = b.rope().len_chars();
    if final_newline && end > 0 && char_at(b, end - 1) != Some('\n') {
        match edits.last_mut() {
            Some(e) if e.range.end == end => e.text = "\n".into(),
            _ => edits.push(Edit::new(end..end, "\n")),
        }
    }
    let keep = carets.clone();
    if !b.apply(edits, carets, EditKind::Other).is_empty() {
        let at: Vec<(usize, usize)> = keep.iter().map(|c| (c.anchor, c.head)).collect();
        if at.len() == 1 && at[0].1 == end {
            carets.map(|_| Caret::at(end));
            carets.clamp(b.rope().len_chars());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `|` is a caret, `[`…`|` in «» a selection: "a «bc|» d".
    fn setup(marked: &str) -> (Buffer, Carets) {
        let (mut text, mut list, mut open) = (String::new(), Vec::new(), None);
        for c in marked.chars() {
            let at = text.chars().count();
            match c {
                '«' => open = Some(at),
                '»' => open = None,
                '|' => list.push(Caret::select(open.unwrap_or(at), at)),
                _ => text.push(c),
            }
        }
        (Buffer::new(&text), Carets::many(list))
    }

    fn show(b: &Buffer, c: &Carets) -> String {
        let mut marks: Vec<(usize, u8, char)> = Vec::new();
        for c in c.iter() {
            if c.has_selection() {
                marks.push((c.range().start, 1, '«'));
                marks.push((c.range().end, 0, '»'));
            } else {
                marks.push((c.head, 1, '|'));
            }
        }
        marks.sort();
        let mut out: Vec<char> = b.rope().to_string().chars().collect();
        for (at, _, m) in marks.into_iter().rev() {
            out.insert(at, m);
        }
        out.into_iter().collect()
    }

    fn after(marked: &str, f: impl FnOnce(&mut Buffer, &mut Carets, &Rules)) -> String {
        let (mut b, mut c) = setup(marked);
        let r = Rules {
            indent: "  ".into(),
            line_comment: Some("//".into()),
            block_comment: Some(("/*".into(), "*/".into())),
            ..Rules::default()
        };
        f(&mut b, &mut c, &r);
        show(&b, &c)
    }

    #[test]
    fn brackets_close_and_are_stepped_over() {
        assert_eq!(after("f|", |b, c, r| type_text(b, c, "(", r)), "f(|)");
        assert_eq!(after("f(|)", |b, c, r| type_text(b, c, ")", r)), "f()|");
        assert_eq!(after("|word", |b, c, r| type_text(b, c, "(", r)), "(|word");
        assert_eq!(after("don|", |b, c, r| type_text(b, c, "'", r)), "don'|");
        assert_eq!(after("x = |", |b, c, r| type_text(b, c, "\"", r)), "x = \"|\"");
        assert_eq!(after("«abc|»", |b, c, r| type_text(b, c, "\"", r)), "\"«abc»\"");
        assert_eq!(after("f(|)", backspace), "f|");
    }

    #[test]
    fn enter_keeps_and_deepens_the_indentation() {
        assert_eq!(after("  a|", newline), "  a\n  |");
        assert_eq!(after("if {|}", newline), "if {\n  |\n}");
        assert_eq!(after("<ul>|</ul>", newline), "<ul>\n  |\n</ul>");
        assert_eq!(after("a|b\nc|d", newline), "a\n|b\nc\n|d");
        assert_eq!(after("{\n  |", |b, c, r| type_text(b, c, "}", r)), "{\n}|");
    }

    #[test]
    fn words_and_lines() {
        assert_eq!(after("let foo_bar|", |b, c, _| delete_word(b, c, true)), "let |");
        assert_eq!(after("a\nb|b\nc", |b, c, _| delete_lines(b, c)), "a\nc|");
        assert_eq!(after("a\nb|", |b, c, _| delete_lines(b, c)), "a|");
        assert_eq!(after("a|b\nc", |b, c, _| duplicate(b, c)), "ab\na|b\nc");
        assert_eq!(after("a|\nb\nc", |b, c, _| move_lines(b, c, true)), "b\na|\nc");
        assert_eq!(after("a\nb\nc|", |b, c, _| move_lines(b, c, false)), "a\nc|\nb");
        assert_eq!(after("a|\n  b", |b, c, _| join_lines(b, c)), "a |b");
    }

    #[test]
    fn tab_moves_lines_and_backspace_goes_back_a_level() {
        assert_eq!(after("«a\nb|»", indent), "  «a\n  b»");
        assert_eq!(after("  a|", unindent), "a|");
        assert_eq!(after("    |x", backspace), "  |x");
        assert_eq!(after("a|", indent), "a |");
    }

    #[test]
    fn comments_come_and_go() {
        assert_eq!(after("  a|\nb", toggle_line_comment), "  // a\nb|");
        assert_eq!(after("«// a\n// b|»", toggle_line_comment), "«a\nb»");
        assert_eq!(after("«a\n\n  b|»", toggle_line_comment), "// «a\n\n//   b»");
        let css = |b: &mut Buffer, c: &mut Carets, r: &Rules| {
            let r = Rules {
                line_comment: None,
                ..r.clone()
            };
            toggle_line_comment(b, c, &r);
        };
        assert_eq!(after("«a: b;|»\n", css), "/* «a: b; */»\n");
        assert_eq!(after("«/* a: b; */|»\n", css), "«a: b;»\n");
    }

    #[test]
    fn the_next_occurrence_joins_the_selection() {
        let twice = |b: &mut Buffer, c: &mut Carets, _: &Rules| {
            add_next_occurrence(b, c);
            add_next_occurrence(b, c);
        };
        assert_eq!(after("a|b x ab ab", twice), "«ab» x «ab» ab");
    }

    #[test]
    fn many_carets_paste_their_own_line() {
        assert_eq!(after("|a\n|b", |b, c, _| paste(b, c, "1\n2")), "1|a\n2|b");
        assert_eq!(after("ab|c", |b, c, _| paste(b, c, "line\n")), "line\nab|c");
    }

    #[test]
    fn saving_tidies() {
        let t = |m| after(m, |b, c, _| tidy_for_save(b, c, true, true));
        assert_eq!(t("a|  \nb"), "a|\nb\n");
        assert_eq!(t("|a\nb  "), "|a\nb\n");
        assert_eq!(t("|"), "|");
    }

    #[test]
    fn brackets_find_their_partner() {
        let b = Buffer::new("a(b[c]d)e");
        assert_eq!(matching_bracket(&b, 1), Some((1, 7)));
        assert_eq!(matching_bracket(&b, 8), Some((7, 1)));
        assert_eq!(matching_bracket(&b, 0), None);
    }

    #[test]
    fn carets_move_by_words_and_keep_their_column() {
        assert_eq!(
            after("ab|  cd", |b, c, _| move_carets(b, c, Motion::WordRight, false)),
            "ab  |cd"
        );
        let down = |b: &mut Buffer, c: &mut Carets, _: &Rules| {
            move_carets(b, c, Motion::Down(1), false);
            move_carets(b, c, Motion::Down(1), false);
        };
        assert_eq!(after("abc|d\nx\nabcd", down), "abcd\nx\nabc|d");
        assert_eq!(
            after("  a|b", |b, c, _| move_carets(b, c, Motion::LineStart, false)),
            "  |ab"
        );
    }
}
