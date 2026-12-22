//! Soft wrap: where a long line breaks to fit the editor, and which screen row
//! each line begins on. One rule serves drawing and counting, so the rows that
//! are drawn are the rows that are scrolled.

use std::collections::HashMap;
use std::ops::Range;

/// The columns where the next rows of a line begin, so that no row is wider than
/// `width`. A row breaks after its last space or tab; a word longer than a row
/// breaks where it must. The rows after the first begin at `indent`, as WebStorm
/// lines them up under the line's own indentation. `width_of` gives a character's
/// advance and `hints` the width of what is drawn before a column (inlay hints,
/// colour boxes).
pub fn breaks(
    text: &str,
    width: f32,
    indent: f32,
    mut width_of: impl FnMut(char) -> f32,
    hints: &[(usize, f32)],
) -> Vec<usize> {
    let mut out = Vec::new();
    if width <= 0.0 {
        return out;
    }
    let (mut x, mut start) = (0.0, 0);
    // The column after the last space of this row, and the x it would begin at.
    let mut after_space: Option<(usize, f32)> = None;
    let mut chars = text.chars().enumerate().peekable();
    while let Some((col, c)) = chars.next() {
        let hint: f32 = hints.iter().filter(|h| h.0 == col).map(|h| h.1).sum();
        let w = hint + width_of(c);
        if x + w > width && col > start {
            match after_space.filter(|s| s.0 > start) {
                Some((at, from)) => {
                    out.push(at);
                    start = at;
                    x = x - from + indent;
                }
                None => {
                    out.push(col);
                    start = col;
                    x = indent;
                }
            }
            after_space = None;
        }
        x += w;
        if (c == ' ' || c == '\t') && chars.peek().is_some_and(|n| n.1 != ' ' && n.1 != '\t') {
            after_space = Some((col + 1, x));
        }
    }
    out
}

/// How far the rows after the first of a line begin: under its indentation, but
/// never so far that less than half the width is left for the text.
pub fn indent(text: &str, width: f32, mut width_of: impl FnMut(char) -> f32) -> f32 {
    let x: f32 = text
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .map(&mut width_of)
        .sum();
    if x > width * 0.5 { 0.0 } else { x }
}

/// Where every line is on screen: the first row of each, and the breaks of the
/// lines that wrap. A hidden (folded) line has no row; without wrapping every
/// shown line has one.
#[derive(Default)]
pub struct Rows {
    /// `first[l]` is the row line `l` begins on; one more entry for the end.
    first: Vec<usize>,
    /// The lines that wrap: where their rows begin, and how far their later rows are moved.
    breaks: HashMap<usize, (Vec<usize>, f32)>,
    /// What these rows were made for; other text, folds or width make them again.
    pub key: Key,
}

#[derive(Default, PartialEq, Clone)]
pub struct Key {
    pub version: u64,
    pub hidden: Vec<Range<usize>>,
    /// The width rows break at, in hundredths of a point; 0 without wrapping.
    pub width: u32,
    pub size: u32,
    pub hints: (Option<(u64, usize)>, Option<u64>, usize),
}

impl Rows {
    /// `breaks_of(l)` is asked only for shown lines, and only when wrapping: the
    /// columns where the line's next rows begin, and how far those rows are moved.
    pub fn new(key: Key, lines: usize, mut breaks_of: impl FnMut(usize) -> (Vec<usize>, f32)) -> Self {
        let wrap = key.width > 0;
        let mut first = Vec::with_capacity(lines + 1);
        let mut breaks = HashMap::new();
        let mut row = 0;
        let mut hidden = key.hidden.iter().peekable();
        for l in 0..lines {
            first.push(row);
            while hidden.next_if(|h| h.end <= l).is_some() {}
            if hidden.peek().is_some_and(|h| h.contains(&l)) {
                continue;
            }
            row += 1;
            if wrap {
                let (b, indent) = breaks_of(l);
                if !b.is_empty() {
                    row += b.len();
                    breaks.insert(l, (b, indent));
                }
            }
        }
        first.push(row);
        Self { first, breaks, key }
    }

    pub fn total(&self) -> usize {
        self.first.last().copied().unwrap_or(0).max(1)
    }

    /// The columns where the rows of a line begin, the first being 0.
    pub fn starts(&self, line: usize) -> Vec<usize> {
        let mut s = vec![0];
        s.extend(self.breaks.get(&line).into_iter().flat_map(|b| b.0.iter().copied()));
        s
    }

    /// How far the rows after the first of a line are moved.
    pub fn indent(&self, line: usize) -> f32 {
        self.breaks.get(&line).map_or(0.0, |b| b.1)
    }

    /// The row of a column of a line. A column at a break is on the row it begins.
    pub fn row_of(&self, line: usize, col: usize) -> usize {
        let first = self.first.get(line).copied().unwrap_or_else(|| self.total());
        first + self.breaks.get(&line).map_or(0, |b| b.0.partition_point(|&s| s <= col))
    }

    /// The line on a row, and which of its rows it is.
    pub fn line_at(&self, row: usize) -> (usize, usize) {
        let lines = self.first.len().saturating_sub(1);
        // The last line beginning at or before the row that has rows of its own.
        let mut l = self
            .first
            .partition_point(|&f| f <= row)
            .saturating_sub(1)
            .min(lines.saturating_sub(1));
        while l > 0 && self.first[l + 1] == self.first[l] {
            l -= 1;
        }
        (l, row.saturating_sub(self.first.get(l).copied().unwrap_or(0)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cut(text: &str, width: f32) -> Vec<String> {
        let b = breaks(text, width, 0.0, |_| 1.0, &[]);
        let mut at = vec![0];
        at.extend(&b);
        at.push(text.chars().count());
        at.windows(2)
            .map(|w| text.chars().skip(w[0]).take(w[1] - w[0]).collect())
            .collect()
    }

    #[test]
    fn a_line_breaks_after_a_space() {
        assert_eq!(
            cut("let total = price * count;", 12.0),
            ["let total = ", "price * ", "count;"]
        );
        // What fits is not broken.
        assert_eq!(cut("short", 12.0), ["short"]);
        assert!(breaks("anything", 0.0, 0.0, |_| 1.0, &[]).is_empty());
    }

    #[test]
    fn a_long_word_breaks_where_it_must() {
        assert_eq!(cut("abcdefghij", 4.0), ["abcd", "efgh", "ij"]);
        assert_eq!(
            cut("go https://example.com/long", 8.0),
            ["go ", "https://", "example.", "com/long"]
        );
    }

    #[test]
    fn hints_and_wide_characters_take_room() {
        // A hint of 3 before column 4 pushes "four" to the next row.
        let b = breaks("one four", 8.0, 0.0, |_| 1.0, &[(4, 3.0)]);
        assert_eq!(b, [4]);
        // A tab is as wide as the font makes it.
        let b = breaks("\tx = 1", 6.0, 0.0, |c| if c == '\t' { 4.0 } else { 1.0 }, &[]);
        assert_eq!(b, [3]);
    }

    #[test]
    fn later_rows_begin_under_the_indentation() {
        // Rows of 10; after the first, they begin at 4 and hold 6.
        let text = "    aaa bbb ccc ddd";
        assert_eq!(indent(text, 10.0, |_| 1.0), 4.0);
        assert_eq!(breaks(text, 10.0, 4.0, |_| 1.0, &[]), [8, 12, 16]);
        // Deeper than half the width: no indentation for the later rows.
        assert_eq!(indent("        x", 10.0, |_| 1.0), 0.0);
    }

    fn key(width: u32, hidden: Vec<Range<usize>>) -> Key {
        Key {
            width,
            hidden,
            ..Key::default()
        }
    }

    #[test]
    fn rows_count_breaks_and_skip_folds() {
        // Line 1 wraps twice; lines 3 and 4 are folded away.
        let r = Rows::new(key(1, std::iter::once(3..5).collect()), 6, |l| {
            if l == 1 { (vec![10, 20], 2.0) } else { (Vec::new(), 0.0) }
        });
        assert_eq!(r.total(), 6);
        assert_eq!((0..6).map(|l| r.row_of(l, 0)).collect::<Vec<_>>(), [0, 1, 4, 5, 5, 5]);
        assert_eq!(r.row_of(1, 15), 2);
        assert_eq!(r.row_of(1, 20), 3);
        assert_eq!(r.line_at(3), (1, 2));
        assert_eq!(r.line_at(4), (2, 0));
        assert_eq!(r.line_at(5), (5, 0));
        assert_eq!(r.starts(1), [0, 10, 20]);
        assert_eq!((r.indent(1), r.indent(2)), (2.0, 0.0));
    }

    #[test]
    fn without_wrapping_a_line_is_a_row() {
        let r = Rows::new(key(0, std::iter::once(1..2).collect()), 4, |_| {
            unreachable!("not asked")
        });
        assert_eq!(r.total(), 3);
        assert_eq!(r.line_at(1), (2, 0));
        assert_eq!(r.row_of(3, 99), 2);
    }
}

#[cfg(test)]
mod timing {
    use super::*;

    /// How long a 50 000-line file takes to break; run with --ignored --nocapture.
    #[test]
    #[ignore = "a measurement, not a check"]
    fn fifty_thousand_lines() {
        let line =
            "    const label = \"item with a rather long description that goes on past the edge of the window\";";
        let lines: Vec<String> = (0..50_000).map(|i| format!("{line} // {i}")).collect();
        let t = std::time::Instant::now();
        let widths = [7.8_f32; 128];
        let r = Rows::new(
            Key {
                width: 1,
                ..Key::default()
            },
            lines.len(),
            |l| {
                let text: String = lines[l].chars().collect();
                let mut w = |c: char| widths.get(c as usize).copied().unwrap_or(7.8);
                let indent = indent(&text, 600.0, &mut w);
                (breaks(&text, 600.0, indent, &mut w, &[]), indent)
            },
        );
        println!("{} rows in {:?}", r.total(), t.elapsed());
    }
}
