//! A terminal screen: reads what a program prints and keeps the picture.

use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Color {
    #[default]
    Default,
    /// 0 to 15 are the theme's, the rest the fixed cube and greys.
    Index(u8),
    Rgb(u8, u8, u8),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Style {
    pub fg: Color,
    pub bg: Color,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    pub reverse: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    /// `\0` is the second half of a wide character.
    pub ch: char,
    pub style: Style,
}

const BLANK: Cell = Cell {
    ch: ' ',
    style: Style {
        fg: Color::Default,
        bg: Color::Default,
        bold: false,
        dim: false,
        italic: false,
        underline: false,
        reverse: false,
    },
};

#[derive(Clone, Debug, Default)]
pub struct Line {
    pub cells: Vec<Cell>,
    /// Goes on in the next line without a line break.
    pub wrapped: bool,
}

impl Line {
    pub fn text(&self) -> String {
        let s: String = self.cells.iter().map(|c| c.ch).filter(|c| *c != '\0').collect();
        s.trim_end().to_string()
    }
}

#[derive(Default)]
enum State {
    #[default]
    Ground,
    Escape,
    /// After ESC and one of `( ) * + #`: one more byte belongs to it.
    Skip,
    Csi(Vec<u8>),
    Osc(Vec<u8>),
    /// A string that is not for us, until ST.
    Ignore,
}

pub struct Screen {
    cols: usize,
    rows: usize,
    /// Scrolled out lines first, then the screen's rows.
    lines: VecDeque<Line>,
    /// The normal screen while a full-screen program runs.
    kept: Option<(VecDeque<Line>, (usize, usize))>,
    row: usize,
    col: usize,
    saved: (usize, usize),
    style: Style,
    top: usize,
    bottom: usize,
    wrap_next: bool,
    state: State,
    utf8: Vec<u8>,
    pub cursor_visible: bool,
    pub app_cursor: bool,
    pub bracketed_paste: bool,
    pub title: String,
    /// What the program asked and must be answered.
    pub replies: Vec<u8>,
    max: usize,
    /// Goes up with every change.
    pub version: u64,
}

impl Screen {
    pub fn new(cols: usize, rows: usize, max: usize) -> Self {
        Self {
            cols: cols.max(2),
            rows: rows.max(1),
            lines: (0..rows.max(1)).map(|_| Line::default()).collect(),
            kept: None,
            row: 0,
            col: 0,
            saved: (0, 0),
            style: Style::default(),
            top: 0,
            bottom: rows.max(1) - 1,
            wrap_next: false,
            state: State::Ground,
            utf8: Vec::new(),
            cursor_visible: true,
            app_cursor: false,
            bracketed_paste: false,
            title: String::new(),
            replies: Vec::new(),
            max,
            version: 0,
        }
    }

    pub fn size(&self) -> (usize, usize) {
        (self.cols, self.rows)
    }

    /// Every line, the scrolled out ones first.
    pub fn lines(&self) -> &VecDeque<Line> {
        &self.lines
    }

    pub fn full_screen(&self) -> bool {
        self.kept.is_some()
    }

    /// The cursor as an index into `lines` and a column.
    pub fn cursor(&self) -> (usize, usize) {
        (self.first() + self.row, self.col.min(self.cols - 1))
    }

    /// Lines up to the last one that has something on it.
    pub fn used(&self) -> usize {
        let last = self
            .lines
            .iter()
            .rposition(|l| !l.cells.is_empty())
            .map_or(0, |i| i + 1);
        last.max(self.first() + self.row + usize::from(self.col > 0))
    }

    fn first(&self) -> usize {
        self.lines.len() - self.rows
    }

    pub fn resize(&mut self, cols: usize, rows: usize) {
        let (cols, rows) = (cols.max(2), rows.max(1));
        if (cols, rows) == (self.cols, self.rows) {
            return;
        }
        let at = self.first() + self.row;
        // Blank rows below the cursor go first, then rows scroll out.
        while self.lines.len() > at + 1
            && self.lines.len() > rows
            && self.lines.back().is_some_and(|l| l.cells.is_empty())
        {
            self.lines.pop_back();
        }
        while self.lines.len() < rows {
            self.lines.push_back(Line::default());
        }
        self.cols = cols;
        self.rows = rows;
        self.row = at.saturating_sub(self.first()).min(rows - 1);
        self.col = self.col.min(cols - 1);
        self.top = 0;
        self.bottom = rows - 1;
        self.wrap_next = false;
        self.version += 1;
    }

    pub fn clear(&mut self) {
        let keep = self.lines[self.first() + self.row].clone();
        self.lines = (0..self.rows).map(|_| Line::default()).collect();
        self.lines[0] = keep;
        self.row = 0;
        self.version += 1;
    }

    /// Text of our own, such as "Process finished".
    pub fn print(&mut self, text: &str) {
        self.feed(text.replace('\n', "\r\n").as_bytes());
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        self.version += 1;
        for &b in bytes {
            self.byte(b);
        }
    }

    fn byte(&mut self, b: u8) {
        match std::mem::take(&mut self.state) {
            State::Ground => self.ground(b),
            State::Escape => self.escape(b),
            State::Skip => {}
            State::Csi(mut p) => match b {
                0x40..=0x7e => self.csi(&p, b),
                0x1b => self.state = State::Escape,
                _ if p.len() < 256 => {
                    p.push(b);
                    self.state = State::Csi(p);
                }
                _ => {}
            },
            State::Osc(mut s) => match b {
                0x07 => self.osc(&s),
                0x1b => {
                    self.osc(&s);
                    self.state = State::Escape;
                }
                _ => {
                    if s.len() < 4096 {
                        s.push(b);
                    }
                    self.state = State::Osc(s);
                }
            },
            State::Ignore => {
                self.state = if b == 0x1b { State::Escape } else { State::Ignore };
            }
        }
    }

    fn ground(&mut self, b: u8) {
        if b >= 0x80 {
            self.utf8.push(b);
            match std::str::from_utf8(&self.utf8) {
                Ok(s) => {
                    let c = s.chars().next();
                    self.utf8.clear();
                    if let Some(c) = c {
                        self.put(c);
                    }
                }
                Err(e) if e.error_len().is_some() || self.utf8.len() >= 4 => {
                    self.utf8.clear();
                    self.put('\u{fffd}');
                }
                Err(_) => {}
            }
            return;
        }
        self.utf8.clear();
        match b {
            0x1b => self.state = State::Escape,
            b'\n' | 0x0b | 0x0c => self.line_feed(),
            b'\r' => {
                self.col = 0;
                self.wrap_next = false;
            }
            0x08 => {
                self.col = self.col.saturating_sub(1);
                self.wrap_next = false;
            }
            b'\t' => {
                let to = ((self.col / 8 + 1) * 8).min(self.cols - 1);
                self.pad_to(to);
                self.col = to;
            }
            0x20..=0x7e => self.put(b as char),
            _ => {}
        }
    }

    fn escape(&mut self, b: u8) {
        match b {
            b'[' => self.state = State::Csi(Vec::new()),
            b']' => self.state = State::Osc(Vec::new()),
            b'P' | b'X' | b'^' | b'_' => self.state = State::Ignore,
            b'(' | b')' | b'*' | b'+' | b'#' | b' ' | b'%' => self.state = State::Skip,
            b'7' => self.saved = (self.row, self.col),
            b'8' => (self.row, self.col) = (self.saved.0.min(self.rows - 1), self.saved.1),
            b'D' => self.line_feed(),
            b'E' => {
                self.col = 0;
                self.line_feed();
            }
            b'M' => {
                if self.row == self.top {
                    self.scroll_down(1);
                } else {
                    self.row = self.row.saturating_sub(1);
                }
            }
            b'c' => {
                let max = self.max;
                let replies = std::mem::take(&mut self.replies);
                let version = self.version;
                *self = Self::new(self.cols, self.rows, max);
                self.replies = replies;
                self.version = version;
            }
            _ => {}
        }
    }

    fn osc(&mut self, s: &[u8]) {
        let text = String::from_utf8_lossy(s);
        if let Some((code, rest)) = text.split_once(';')
            && matches!(code, "0" | "2")
        {
            self.title = rest.chars().filter(|c| !c.is_control()).take(200).collect();
        }
    }

    fn line(&mut self, row: usize) -> &mut Line {
        let i = self.first() + row;
        &mut self.lines[i]
    }

    fn pad_to(&mut self, col: usize) {
        let row = self.row;
        let l = self.line(row);
        if l.cells.len() < col {
            l.cells.resize(col, BLANK);
        }
    }

    fn put(&mut self, c: char) {
        let w = width(c);
        if w == 0 {
            return;
        }
        if self.wrap_next || self.col + w > self.cols {
            let row = self.row;
            self.line(row).wrapped = true;
            self.col = 0;
            self.line_feed();
        }
        let (row, col, style) = (self.row, self.col, self.style);
        self.pad_to(col + w);
        let l = self.line(row);
        l.cells[col] = Cell { ch: c, style };
        if w == 2 {
            l.cells[col + 1] = Cell { ch: '\0', style };
        }
        self.wrap_next = col + w >= self.cols;
        self.col = (col + w)
            .min(self.cols - 1)
            .max(if self.wrap_next { self.cols - 1 } else { 0 });
    }

    fn line_feed(&mut self) {
        self.wrap_next = false;
        if self.row == self.bottom {
            self.scroll_up(1);
        } else if self.row + 1 < self.rows {
            self.row += 1;
        }
    }

    fn scroll_up(&mut self, n: usize) {
        for _ in 0..n.min(self.rows) {
            if self.top == 0 && self.bottom == self.rows - 1 {
                self.lines.push_back(Line::default());
                let limit = if self.kept.is_some() {
                    self.rows
                } else {
                    self.max + self.rows
                };
                while self.lines.len() > limit {
                    self.lines.pop_front();
                }
            } else {
                let f = self.first();
                self.lines.remove(f + self.top);
                self.lines.insert(f + self.bottom, Line::default());
            }
        }
    }

    fn scroll_down(&mut self, n: usize) {
        for _ in 0..n.min(self.rows) {
            let f = self.first();
            self.lines.remove(f + self.bottom);
            self.lines.insert(f + self.top, Line::default());
        }
    }

    fn csi(&mut self, p: &[u8], end: u8) {
        let private = p.first().copied().filter(|b| matches!(b, b'?' | b'>' | b'<' | b'='));
        let body = String::from_utf8_lossy(&p[usize::from(private.is_some())..]).into_owned();
        if body.contains(' ') || body.contains('!') || body.contains('$') {
            return;
        }
        let nums: Vec<Option<usize>> = body.split([';', ':']).map(|n| n.parse().ok()).collect();
        let n = |i: usize, or: usize| {
            nums.get(i)
                .copied()
                .flatten()
                .filter(|v| *v > 0)
                .unwrap_or(or)
                .min(10_000)
        };
        if private == Some(b'?') {
            for m in nums.into_iter().flatten() {
                match (m, end) {
                    (1, b'h' | b'l') => self.app_cursor = end == b'h',
                    (25, b'h' | b'l') => self.cursor_visible = end == b'h',
                    (2004, b'h' | b'l') => self.bracketed_paste = end == b'h',
                    (47 | 1047 | 1049, b'h') => self.enter_full(),
                    (47 | 1047 | 1049, b'l') => self.leave_full(),
                    _ => {}
                }
            }
            return;
        }
        if private.is_some() {
            return;
        }
        self.wrap_next &= end == b'm';
        let (last_row, last_col) = (self.rows - 1, self.cols - 1);
        match end {
            b'A' => self.row = self.row.saturating_sub(n(0, 1)),
            b'B' | b'e' => self.row = (self.row + n(0, 1)).min(last_row),
            b'C' | b'a' => self.col = (self.col + n(0, 1)).min(last_col),
            b'D' => self.col = self.col.saturating_sub(n(0, 1)),
            b'E' => (self.row, self.col) = ((self.row + n(0, 1)).min(last_row), 0),
            b'F' => (self.row, self.col) = (self.row.saturating_sub(n(0, 1)), 0),
            b'G' | b'`' => self.col = (n(0, 1) - 1).min(last_col),
            b'd' => self.row = (n(0, 1) - 1).min(last_row),
            b'H' | b'f' => {
                self.row = (n(0, 1) - 1).min(last_row);
                self.col = (n(1, 1) - 1).min(last_col);
            }
            b'J' => match n(0, 0) {
                0 => {
                    self.erase(self.col, usize::MAX);
                    for r in self.row + 1..self.rows {
                        *self.line(r) = Line::default();
                    }
                }
                1 => {
                    self.erase(0, self.col + 1);
                    for r in 0..self.row {
                        *self.line(r) = Line::default();
                    }
                }
                2 if self.kept.is_none() => {
                    // What was there stays readable above.
                    let used = (0..self.rows).rev().find(|r| !self.line(*r).cells.is_empty());
                    if let Some(u) = used {
                        let (t, b) = (self.top, self.bottom);
                        (self.top, self.bottom) = (0, self.rows - 1);
                        self.scroll_up(u + 1);
                        (self.top, self.bottom) = (t, b);
                        for r in 0..self.rows {
                            *self.line(r) = Line::default();
                        }
                    }
                }
                2 => {
                    for r in 0..self.rows {
                        *self.line(r) = Line::default();
                    }
                }
                3 => {
                    let f = self.first();
                    self.lines.drain(..f);
                }
                _ => {}
            },
            b'K' => match n(0, 0) {
                0 => self.erase(self.col, usize::MAX),
                1 => self.erase(0, self.col + 1),
                _ => self.erase(0, usize::MAX),
            },
            b'X' => self.erase(self.col, self.col + n(0, 1)),
            b'P' => {
                let (row, col) = (self.row, self.col);
                let l = self.line(row);
                let end = (col + n(0, 1)).min(l.cells.len());
                if col < end {
                    l.cells.drain(col..end);
                }
            }
            b'@' => {
                let (row, col, cols) = (self.row, self.col, self.cols);
                self.pad_to(col);
                let l = self.line(row);
                for _ in 0..n(0, 1).min(cols) {
                    l.cells.insert(col, BLANK);
                }
                l.cells.truncate(cols);
            }
            b'L' | b'M' if (self.top..=self.bottom).contains(&self.row) => {
                let top = std::mem::replace(&mut self.top, self.row);
                let was_full = (top, self.top) == (0, 0);
                if end == b'L' {
                    self.scroll_down(n(0, 1));
                } else if was_full && self.bottom == self.rows - 1 {
                    // Deleted lines do not belong in the history.
                    for _ in 0..n(0, 1).min(self.rows) {
                        let f = self.first();
                        self.lines.remove(f);
                        self.lines.push_back(Line::default());
                    }
                } else {
                    self.scroll_up(n(0, 1));
                }
                self.top = top;
            }
            b'S' => self.scroll_up(n(0, 1)),
            b'T' => self.scroll_down(n(0, 1)),
            b'r' => {
                let (t, b) = (n(0, 1) - 1, n(1, self.rows).min(self.rows) - 1);
                if t < b {
                    (self.top, self.bottom) = (t, b);
                    (self.row, self.col) = (0, 0);
                }
            }
            b's' => self.saved = (self.row, self.col),
            b'u' => (self.row, self.col) = (self.saved.0.min(last_row), self.saved.1.min(last_col)),
            b'n' if n(0, 0) == 6 => {
                let r = format!("\x1b[{};{}R", self.row + 1, self.col + 1);
                self.replies.extend(r.bytes());
            }
            b'c' => self.replies.extend(b"\x1b[?62;22c"),
            b'm' => self.sgr(&body),
            _ => {}
        }
    }

    fn enter_full(&mut self) {
        if self.kept.is_none() {
            let blank = (0..self.rows).map(|_| Line::default()).collect();
            let old = std::mem::replace(&mut self.lines, blank);
            self.kept = Some((old, (self.row, self.col)));
            (self.row, self.col) = (0, 0);
        }
    }

    fn leave_full(&mut self) {
        if let Some((mut lines, (row, col))) = self.kept.take() {
            while lines.len() < self.rows {
                lines.push_back(Line::default());
            }
            self.lines = lines;
            (self.row, self.col) = (row.min(self.rows - 1), col.min(self.cols - 1));
            (self.top, self.bottom) = (0, self.rows - 1);
        }
    }

    fn erase(&mut self, from: usize, to: usize) {
        let row = self.row;
        let bg = Style {
            bg: self.style.bg,
            ..Style::default()
        };
        let cols = self.cols;
        let l = self.line(row);
        if bg.bg != Color::Default && to > l.cells.len() {
            l.cells.resize(to.min(cols), BLANK);
        }
        let len = l.cells.len();
        if to >= len && bg.bg == Color::Default {
            l.cells.truncate(from);
        } else {
            for c in l.cells.iter_mut().take(to).skip(from) {
                *c = Cell { ch: ' ', style: bg };
            }
        }
    }

    fn sgr(&mut self, body: &str) {
        let nums: Vec<usize> = body.split([';', ':']).map(|n| n.parse().unwrap_or(0)).collect();
        let mut i = 0;
        let s = &mut self.style;
        while i < nums.len() {
            match nums[i] {
                0 => *s = Style::default(),
                1 => s.bold = true,
                2 => s.dim = true,
                3 => s.italic = true,
                4 => s.underline = true,
                7 => s.reverse = true,
                21 | 22 => (s.bold, s.dim) = (false, false),
                23 => s.italic = false,
                24 => s.underline = false,
                27 => s.reverse = false,
                n @ 30..=37 => s.fg = Color::Index((n - 30) as u8),
                n @ 90..=97 => s.fg = Color::Index((n - 82) as u8),
                n @ 40..=47 => s.bg = Color::Index((n - 40) as u8),
                n @ 100..=107 => s.bg = Color::Index((n - 92) as u8),
                39 => s.fg = Color::Default,
                49 => s.bg = Color::Default,
                n @ (38 | 48) => {
                    let byte = |k: usize| nums.get(i + k).map(|v| (*v).min(255) as u8);
                    let c = match (nums.get(i + 1), byte(2), byte(3), byte(4)) {
                        (Some(5), Some(x), ..) => {
                            i += 2;
                            Some(Color::Index(x))
                        }
                        (Some(2), Some(r), Some(g), Some(b)) => {
                            i += 4;
                            Some(Color::Rgb(r, g, b))
                        }
                        _ => None,
                    };
                    if let Some(c) = c {
                        *(if n == 38 { &mut s.fg } else { &mut s.bg }) = c;
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }
}

/// Columns a character takes.
pub fn width(c: char) -> usize {
    match c as u32 {
        0x300..=0x36f | 0x200b..=0x200f | 0xfe00..=0xfe0f | 0x20d0..=0x20ff => 0,
        0x1100..=0x115f
        | 0x2e80..=0x303e
        | 0x3041..=0xa4cf
        | 0xac00..=0xd7a3
        | 0xf900..=0xfaff
        | 0xfe30..=0xfe6f
        | 0xff00..=0xff60
        | 0xffe0..=0xffe6
        | 0x1f300..=0x1f64f
        | 0x1f680..=0x1f6ff
        | 0x1f900..=0x1f9ff
        | 0x20000..=0x3fffd => 2,
        _ => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &Screen) -> Vec<String> {
        s.lines().iter().take(s.used()).map(Line::text).collect()
    }

    fn after(cols: usize, rows: usize, input: &str) -> Screen {
        let mut s = Screen::new(cols, rows, 100);
        s.feed(input.as_bytes());
        s
    }

    #[test]
    fn prints_wraps_and_scrolls() {
        let s = after(4, 2, "abcdef\r\nx\r\ny");
        assert_eq!(text(&s), ["abcd", "ef", "x", "y"]);
        assert!(s.lines()[0].wrapped);
        assert_eq!(s.cursor(), (3, 1));
    }

    #[test]
    fn a_progress_bar_stays_one_line() {
        assert_eq!(text(&after(20, 3, "10%\r50%\r\x1b[K100%\r\n")), ["100%"]);
    }

    #[test]
    fn colours_and_split_sequences() {
        let mut s = Screen::new(20, 2, 10);
        for part in ["\x1b[3", "1mr\x1b[38;5;200mp\x1b[38;2;1;2;3mx\x1b[0m", "\u{e9}"] {
            for b in part.bytes() {
                s.feed(&[b]);
            }
        }
        let c: Vec<Color> = s.lines()[0].cells.iter().map(|c| c.style.fg).collect();
        assert_eq!(
            c,
            [Color::Index(1), Color::Index(200), Color::Rgb(1, 2, 3), Color::Default]
        );
        assert_eq!(s.lines()[0].cells[3].ch, 'é');
    }

    #[test]
    fn a_full_screen_program_gives_the_screen_back() {
        let s = after(10, 3, "$ vi\r\n\x1b[?1049h\x1b[2J\x1b[Hfull\x1b[?1049l$ ");
        assert_eq!(text(&s), ["$ vi", "$"]);
    }

    #[test]
    fn clearing_keeps_the_history() {
        let s = after(10, 3, "a\r\nb\x1b[2J\x1b[Hc");
        assert_eq!(text(&s), ["a", "b", "c"]);
    }

    #[test]
    fn regions_and_answers() {
        let s = after(10, 4, "1\r\n2\r\n3\r\n4\x1b[2;3r\x1b[3;1H\n\x1b[6n");
        assert_eq!(text(&s), ["1", "3", "", "4"]);
        assert_eq!(s.replies, b"\x1b[3;1R");
    }

    #[test]
    fn resizing_keeps_the_text() {
        let mut s = after(10, 4, "a\r\nb\r\nc");
        s.resize(10, 2);
        assert_eq!(text(&s), ["a", "b", "c"]);
        s.resize(10, 5);
        s.feed(b"!");
        assert_eq!(text(&s), ["a", "b", "c!"]);
    }

    #[test]
    fn nonsense_never_panics() {
        let mut s = Screen::new(5, 3, 10);
        let mut x = 1u32;
        for _ in 0..200_000 {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let pick = b"\x1b[;?0123456789hlmHJKLMPSTXr@ABCD\n\r\t\x08abc\xe4\xb8\xad]c78";
            s.feed(&[pick[(x >> 16) as usize % pick.len()]]);
            if x.is_multiple_of(997) {
                s.resize((x >> 8) as usize % 12, (x >> 4) as usize % 7);
            }
        }
    }
}
