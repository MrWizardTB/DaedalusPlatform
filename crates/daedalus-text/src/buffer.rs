use std::ops::Range;
use std::time::{Duration, Instant};

use ropey::Rope;

use crate::{Caret, Carets};

/// Replace `range` (characters) by `text`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub range: Range<usize>,
    pub text: String,
}

impl Edit {
    pub fn new(range: Range<usize>, text: impl Into<String>) -> Self {
        Self {
            range,
            text: text.into(),
        }
    }
}

/// What a parser needs to follow an edit: bytes, and (line, byte column).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    pub start_byte: usize,
    pub old_end_byte: usize,
    pub new_end_byte: usize,
    pub start: (usize, usize),
    pub old_end: (usize, usize),
    pub new_end: (usize, usize),
}

/// Edits of the same kind that follow each other are undone together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKind {
    Typing,
    Deleting,
    Other,
}

struct Step {
    /// Undo edits, in the order they must be applied.
    back: Vec<Edit>,
    forward: Vec<Edit>,
    before: Carets,
    after: Carets,
    kind: EditKind,
    at: Instant,
}

const PAUSE: Duration = Duration::from_millis(1500);
const MAX_STEPS: usize = 2000;

pub struct Buffer {
    rope: Rope,
    crlf: bool,
    /// The file starts with a UTF-8 byte-order mark, written back on save.
    bom: bool,
    version: u64,
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// Length of `undo` when the file was last saved; `None` if that state is gone.
    saved: Option<usize>,
    changes: Vec<Change>,
    /// The last edits, as (version after it, start, characters removed, characters
    /// put in), so a place in an older version can be followed to now.
    log: std::collections::VecDeque<(u64, usize, usize, usize)>,
    /// The next edit joins the last undo step whatever its kind.
    join_next: bool,
}

/// How many edits a place can be followed through.
const LOG: usize = 4096;

impl Buffer {
    pub fn new(text: &str) -> Self {
        let crlf = text.contains("\r\n");
        let rope = if crlf {
            Rope::from_str(&text.replace("\r\n", "\n"))
        } else {
            Rope::from_str(text)
        };
        Self {
            rope,
            crlf,
            bom: false,
            version: 0,
            undo: Vec::new(),
            redo: Vec::new(),
            saved: Some(0),
            changes: Vec::new(),
            log: std::collections::VecDeque::new(),
            join_next: false,
        }
    }

    pub fn rope(&self) -> &Rope {
        &self.rope
    }

    /// The text with its own line endings, as it belongs on disk.
    pub fn to_disk(&self) -> String {
        let text = self.rope.to_string();
        let text = if self.crlf { text.replace('\n', "\r\n") } else { text };
        if self.bom { format!("\u{feff}{text}") } else { text }
    }

    pub fn bom(&self) -> bool {
        self.bom
    }

    /// Whether the file is written with a byte-order mark; the text stays as it is.
    pub fn set_bom(&mut self, bom: bool) {
        self.bom = bom;
    }

    pub fn line_ending(&self) -> &'static str {
        if self.crlf { "CRLF" } else { "LF" }
    }

    pub fn crlf(&self) -> bool {
        self.crlf
    }

    pub fn set_crlf(&mut self, crlf: bool) {
        if self.crlf != crlf {
            self.crlf = crlf;
            self.saved = None;
        }
    }

    /// Goes up with every change.
    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn is_dirty(&self) -> bool {
        self.saved != Some(self.undo.len())
    }

    pub fn mark_saved(&mut self) {
        self.saved = Some(self.undo.len());
        if let Some(step) = self.undo.last_mut() {
            step.kind = EditKind::Other;
        }
    }

    /// The changes since the last call, for an incremental parser.
    /// The changes since they were last taken.
    pub fn changes(&self) -> &[Change] {
        &self.changes
    }

    pub fn take_changes(&mut self) -> Vec<Change> {
        std::mem::take(&mut self.changes)
    }

    pub fn len_lines(&self) -> usize {
        self.rope.len_lines()
    }

    /// Characters in `line`, without its line break.
    pub fn line_len(&self, line: usize) -> usize {
        if line >= self.rope.len_lines() {
            return 0;
        }
        let l = self.rope.line(line);
        let n = l.len_chars();
        if n > 0 && l.char(n - 1) == '\n' { n - 1 } else { n }
    }

    pub fn line_text(&self, line: usize) -> String {
        if line >= self.rope.len_lines() {
            return String::new();
        }
        self.rope.line(line).slice(..self.line_len(line)).to_string()
    }

    /// (line, column) of a position.
    pub fn line_col(&self, pos: usize) -> (usize, usize) {
        let pos = pos.min(self.rope.len_chars());
        let line = self.rope.char_to_line(pos);
        (line, pos - self.rope.line_to_char(line))
    }

    /// The position of a line and column, held inside the text.
    pub fn pos(&self, line: usize, col: usize) -> usize {
        let line = line.min(self.rope.len_lines().saturating_sub(1));
        self.rope.line_to_char(line) + col.min(self.line_len(line))
    }

    /// Column in UTF-16 units, as language servers count.
    pub fn to_utf16(&self, pos: usize) -> (usize, usize) {
        let (line, col) = self.line_col(pos);
        let l = self.rope.line(line);
        (line, l.char_to_utf16_cu(col))
    }

    pub fn from_utf16(&self, line: usize, unit: usize) -> usize {
        if line >= self.rope.len_lines() {
            return self.rope.len_chars();
        }
        let l = self.rope.line(line);
        let col = l.utf16_cu_to_char(unit.min(l.len_utf16_cu()));
        self.pos(line, col)
    }

    pub fn slice(&self, range: Range<usize>) -> String {
        let end = range.end.min(self.rope.len_chars());
        self.rope.slice(range.start.min(end)..end).to_string()
    }

    /// Applies `edits` as one undo step. They must not overlap. Returns the
    /// new place of every edit, in the order of the text.
    pub fn apply(&mut self, mut edits: Vec<Edit>, carets: &mut Carets, kind: EditKind) -> Vec<Range<usize>> {
        edits.retain(|e| !(e.range.is_empty() && e.text.is_empty()));
        if edits.is_empty() {
            return Vec::new();
        }
        edits.sort_by_key(|e| (e.range.start, e.range.end));
        debug_assert!(edits.windows(2).all(|w| w[0].range.end <= w[1].range.start));
        let before = carets.clone();
        let (back, places) = self.replace(&edits);
        // A caret stays with its text, and ends behind what it typed.
        carets.map(|c| Caret {
            anchor: shift(c.anchor, &edits),
            head: shift(c.head, &edits),
            goal: None,
        });
        self.redo.clear();
        if self.saved.is_some_and(|s| s > self.undo.len()) {
            self.saved = None;
        }
        let now = Instant::now();
        let forced = std::mem::take(&mut self.join_next) && !self.undo.is_empty();
        let joins = forced
            || kind != EditKind::Other
                && self.saved != Some(self.undo.len())
                && self
                    .undo
                    .last()
                    .is_some_and(|s| s.kind == kind && now.duration_since(s.at) < PAUSE && s.after == before)
                && !edits.iter().any(|e| e.text.contains('\n'));
        if joins && let Some(step) = self.undo.last_mut() {
            // Undone in reverse: the newest edits first.
            let mut all = back;
            all.append(&mut step.back);
            step.back = all;
            step.forward.extend(edits.into_iter().rev());
            step.after = carets.clone();
            step.at = now;
        } else {
            self.undo.push(Step {
                back,
                forward: edits.into_iter().rev().collect(),
                before,
                after: carets.clone(),
                kind,
                at: now,
            });
            if self.undo.len() > MAX_STEPS {
                self.undo.remove(0);
                self.saved = self.saved.and_then(|s| s.checked_sub(1));
            }
        }
        places
    }

    /// Applies `edits` into the last undo step, as one with the edit before them: what
    /// follows an edit by itself (a closing tag renamed with its opening tag) is undone
    /// with it.
    pub fn apply_with_last(&mut self, edits: Vec<Edit>, carets: &mut Carets) -> Vec<Range<usize>> {
        let kind = self.undo.last().map_or(EditKind::Other, |s| s.kind);
        self.join_next = true;
        let places = self.apply(edits, carets, kind);
        self.join_next = false;
        places
    }

    /// Makes sure the next edit starts a new undo step.
    pub fn break_undo(&mut self) {
        if let Some(step) = self.undo.last_mut() {
            step.kind = EditKind::Other;
        }
    }

    pub fn undo(&mut self, carets: &mut Carets) -> bool {
        let Some(step) = self.undo.pop() else {
            return false;
        };
        for e in &step.back {
            self.replace_one(e);
        }
        *carets = step.before.clone();
        self.redo.push(step);
        true
    }

    pub fn redo(&mut self, carets: &mut Carets) -> bool {
        let Some(step) = self.redo.pop() else {
            return false;
        };
        for e in &step.forward {
            self.replace_one(e);
        }
        *carets = step.after.clone();
        self.undo.push(step);
        true
    }

    /// Replaces the whole text (a file that changed on disk), keeping undo.
    pub fn set_text(&mut self, text: &str, carets: &mut Carets) {
        let text = text.replace("\r\n", "\n");
        let old = self.rope.to_string();
        if old == text {
            return;
        }
        // Only the part that differs, so carets and the view stay put.
        let head = old.chars().zip(text.chars()).take_while(|(a, b)| a == b).count();
        let tail = old
            .chars()
            .rev()
            .zip(text.chars().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let (old_len, new_len) = (old.chars().count(), text.chars().count());
        let tail = tail.min(old_len - head).min(new_len - head);
        let middle: String = text.chars().skip(head).take(new_len - head - tail).collect();
        self.apply(vec![Edit::new(head..old_len - tail, middle)], carets, EditKind::Other);
    }

    /// Applies sorted edits from the end. Returns the edits that undo them
    /// and where each new text is now.
    fn replace(&mut self, edits: &[Edit]) -> (Vec<Edit>, Vec<Range<usize>>) {
        let mut removed: Vec<String> = edits.iter().rev().map(|e| self.replace_one(e)).collect();
        removed.reverse();
        let mut moved = 0isize;
        let mut places = Vec::with_capacity(edits.len());
        let mut back = Vec::with_capacity(edits.len());
        for (e, old) in edits.iter().zip(removed) {
            let start = (e.range.start as isize + moved) as usize;
            let len = e.text.chars().count();
            places.push(start..start + len);
            // Undone front to back, so each place is where the text is then.
            back.push(Edit::new(e.range.start..e.range.start + len, old));
            moved += len as isize - e.range.len() as isize;
        }
        (back, places)
    }

    /// Applies one edit and returns the text it removed.
    fn replace_one(&mut self, e: &Edit) -> String {
        let r = &mut self.rope;
        let point = |r: &Rope, c: usize| {
            let line = r.char_to_line(c);
            (line, r.char_to_byte(c) - r.line_to_byte(line))
        };
        let (start_byte, old_end_byte) = (r.char_to_byte(e.range.start), r.char_to_byte(e.range.end));
        let (start, old_end) = (point(r, e.range.start), point(r, e.range.end));
        let removed = r.slice(e.range.clone()).to_string();
        r.remove(e.range.clone());
        r.insert(e.range.start, &e.text);
        let new_end = e.range.start + e.text.chars().count();
        self.changes.push(Change {
            start_byte,
            old_end_byte,
            new_end_byte: start_byte + e.text.len(),
            start,
            old_end,
            new_end: point(r, new_end),
        });
        self.version += 1;
        if self.log.len() == LOG {
            self.log.pop_front();
        }
        let inserted = new_end - e.range.start;
        self.log
            .push_back((self.version, e.range.start, e.range.len(), inserted));
        removed
    }

    /// Where a place of the text as it was at `version` is now: after what was put in
    /// before it, at the start of what was taken away around it. `None` when the
    /// edits since then are no longer known.
    pub fn follow(&self, version: u64, pos: usize) -> Option<usize> {
        if version == self.version {
            return Some(pos);
        }
        let first = self.log.front()?.0;
        if version + 1 < first {
            return None;
        }
        let mut p = pos;
        for &(v, start, removed, inserted) in &self.log {
            if v <= version {
                continue;
            }
            if p >= start + removed && (removed > 0 || p > start) {
                p = p - removed + inserted;
            } else if p > start {
                p = start;
            }
        }
        Some(p)
    }
}

/// Where `pos` is after `edits` (sorted, in old positions).
fn shift(pos: usize, edits: &[Edit]) -> usize {
    let mut moved = 0isize;
    for e in edits {
        if e.range.start > pos {
            break;
        }
        let len = e.text.chars().count() as isize;
        if pos <= e.range.end {
            return (e.range.start as isize + moved + len) as usize;
        }
        moved += len - e.range.len() as isize;
    }
    (pos as isize + moved) as usize
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_place_is_followed_through_later_edits() {
        let mut b = Buffer::new("one\ntwo\nthree\n");
        let mut c = Carets::default();
        let then = b.version();
        let at = 8; // the "t" of "three"
        b.apply(vec![Edit::new(0..0, "zero\n")], &mut c, EditKind::Other);
        b.apply(vec![Edit::new(4..7, "2")], &mut c, EditKind::Other); // "two" in old terms moved, still before
        let now = b.follow(then, at).unwrap();
        assert_eq!(b.slice(now..now + 5), "three");
        // Taken away around it: the place is where that text was.
        let v = b.version();
        b.apply(vec![Edit::new(now - 1..now + 2, "")], &mut c, EditKind::Other);
        assert_eq!(b.follow(v, now), Some(now - 1));
        // Undo is followed too.
        let v = b.version();
        b.undo(&mut c);
        assert_eq!(b.follow(v, now - 1), Some(now - 1));
        assert_eq!(b.follow(b.version(), 3), Some(3));
    }

    use super::*;

    fn buf(t: &str) -> (Buffer, Carets) {
        (Buffer::new(t), Carets::default())
    }

    #[test]
    fn what_follows_an_edit_is_undone_with_it() {
        let mut b = Buffer::new("<div></div>");
        let mut c = Carets::one(Caret::select(4, 4));
        b.apply(vec![Edit::new(3..4, "")], &mut c, EditKind::Deleting);
        b.apply_with_last(vec![Edit::new(8..9, "")], &mut c);
        assert_eq!(b.rope().to_string(), "<di></di>");
        assert!(b.undo(&mut c));
        assert_eq!(b.rope().to_string(), "<div></div>");
        assert!(!b.is_dirty());
    }

    #[test]
    fn several_edits_undo_and_redo_together() {
        let mut b = Buffer::new("one two three");
        let mut c = Carets::many(vec![Caret::select(0, 3), Caret::select(8, 13)]);
        let places = b.apply(
            vec![Edit::new(8..13, "3"), Edit::new(0..3, "first")],
            &mut c,
            EditKind::Other,
        );
        assert_eq!(b.rope().to_string(), "first two 3");
        assert_eq!(places, vec![0..5, 10..11]);
        assert_eq!(c.iter().map(|c| c.head).collect::<Vec<_>>(), vec![5, 11]);
        assert!(b.undo(&mut c));
        assert_eq!(b.rope().to_string(), "one two three");
        assert!(b.redo(&mut c));
        assert_eq!(b.rope().to_string(), "first two 3");
        assert!(b.undo(&mut c));
        assert!(!b.is_dirty());
    }

    #[test]
    fn typing_is_one_step_and_saving_ends_it() {
        let (mut b, mut c) = buf("");
        for ch in ["a", "b", "c"] {
            let at = c.primary().head;
            b.apply(vec![Edit::new(at..at, ch)], &mut c, EditKind::Typing);
        }
        b.mark_saved();
        b.apply(vec![Edit::new(3..3, "d")], &mut c, EditKind::Typing);
        assert!(b.is_dirty());
        b.undo(&mut c);
        assert_eq!(b.rope().to_string(), "abc");
        assert!(!b.is_dirty());
        b.undo(&mut c);
        assert_eq!(b.rope().to_string(), "");
        b.redo(&mut c);
        assert_eq!(b.rope().to_string(), "abc");
        assert_eq!(c.primary().head, 3);
    }

    #[test]
    fn windows_line_endings_survive() {
        let (b, _) = buf("a\r\nb\r\n");
        assert_eq!(b.len_lines(), 3);
        assert_eq!(b.line_len(0), 1);
        assert_eq!(b.to_disk(), "a\r\nb\r\n");
        let mut b = b;
        b.set_bom(true);
        assert_eq!(b.to_disk(), "\u{feff}a\r\nb\r\n");
    }

    #[test]
    fn utf16_columns_match_language_servers() {
        let (b, _) = buf("a😀b\nx");
        assert_eq!(b.to_utf16(2), (0, 3));
        assert_eq!(b.from_utf16(0, 3), 2);
        assert_eq!(b.from_utf16(9, 0), 5);
    }

    #[test]
    fn a_file_changed_on_disk_keeps_the_caret() {
        let mut b = Buffer::new("aa\nbb\ncc");
        let mut c = Carets::one(Caret::at(7));
        b.set_text("aa\nbXb\ncc", &mut c);
        assert_eq!(b.rope().to_string(), "aa\nbXb\ncc");
        assert_eq!(c.primary().head, 8);
    }

    #[test]
    fn changes_say_bytes_and_points() {
        let (mut b, mut c) = buf("é\nx");
        b.apply(vec![Edit::new(2..3, "yy\nz")], &mut c, EditKind::Other);
        assert_eq!(
            b.take_changes(),
            vec![Change {
                start_byte: 3,
                old_end_byte: 4,
                new_end_byte: 7,
                start: (1, 0),
                old_end: (1, 1),
                new_end: (2, 1),
            }]
        );
    }
}
