//! The Daedalus brand: the Labyrinth Tile, the drawn name, and the maze with
//! the one thread that leads through it.

use egui::{Color32, Painter, Pos2, Rect, Stroke, pos2, vec2};

use crate::icons;
use crate::theme::{GOLD, NIGHT, mix};

/// The main mark, for dark or for light grounds.
pub fn mark(p: &Painter, rect: Rect, on_dark: bool) {
    let small = rect.width() <= 32.0;
    let svg: &'static [u8] = match (small, on_dark) {
        (true, true) => include_bytes!("../../../assets/brand/symbol-small-on-dark.svg"),
        (true, false) => include_bytes!("../../../assets/brand/symbol-small.svg"),
        (false, true) => include_bytes!("../../../assets/brand/symbol-on-dark.svg"),
        (false, false) => include_bytes!("../../../assets/brand/symbol.svg"),
    };
    icons::draw(p, "mark", svg, rect, None);
}

/// The name as it is drawn in the brand kit, never typed. Returns its size.
pub fn wordmark(p: &Painter, at: Pos2, height: f32, color: Color32) -> egui::Vec2 {
    let size = vec2(height * 632.0 / 124.0, height);
    let svg = include_bytes!("../../../assets/brand/wordmark.svg");
    icons::draw(p, "wordmark", svg, Rect::from_min_size(at, size), Some(color));
    size
}

/// The width of the drawn name at `height`.
pub fn wordmark_width(height: f32) -> f32 {
    height * 632.0 / 124.0
}

/// The product under the name, as the site writes its headings: light, in capitals, a
/// little apart. "Daedalus Web" gives "WEB". Laid out, to be placed by the caller.
pub fn product_name(p: &Painter, name: &str, size: f32, color: Color32) -> std::sync::Arc<egui::Galley> {
    let product = name.trim_start_matches("Daedalus").trim().to_uppercase();
    let mut job = egui::text::LayoutJob::default();
    job.append(
        &product,
        0.0,
        egui::TextFormat {
            font_id: crate::theme::brand(size),
            color,
            extra_letter_spacing: size * 0.035,
            ..Default::default()
        },
    );
    p.layout_job(job)
}

/// A maze of `cols` by `rows` cells and the way through it. The same seed
/// gives the same maze.
pub struct Maze {
    cols: usize,
    rows: usize,
    /// Is the wall to the right and below each cell still there?
    right: Vec<bool>,
    below: Vec<bool>,
    /// Cells from the entrance to the centre.
    way: Vec<(usize, usize)>,
}

impl Maze {
    pub fn new(cols: usize, rows: usize, mut seed: u32) -> Self {
        let mut m = Self {
            cols,
            rows,
            right: vec![true; cols * rows],
            below: vec![true; cols * rows],
            way: Vec::new(),
        };
        let mut random = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as usize % n
        };
        let start = (0, rows / 2);
        let goal = (cols / 2, rows / 2);
        let mut seen = vec![false; cols * rows];
        let mut path = vec![start];
        seen[start.1 * cols] = true;
        while let Some(&(x, y)) = path.last() {
            if (x, y) == goal && m.way.is_empty() {
                m.way = path.clone();
            }
            let mut next = Vec::new();
            for (dx, dy) in [(1isize, 0isize), (-1, 0), (0, 1), (0, -1)] {
                let (a, b) = (x as isize + dx, y as isize + dy);
                if a >= 0 && b >= 0 && (a as usize) < cols && (b as usize) < rows {
                    let (a, b) = (a as usize, b as usize);
                    if !seen[b * cols + a] {
                        next.push((a, b));
                    }
                }
            }
            if next.is_empty() {
                path.pop();
                continue;
            }
            let (a, b) = next[random(next.len())];
            seen[b * cols + a] = true;
            if a != x {
                m.right[y * cols + a.min(x)] = false;
            } else {
                m.below[b.min(y) * cols + x] = false;
            }
            path.push((a, b));
        }
        m
    }

    /// Draws it in `rect`; `t` from 0 to 1 is how far the thread has come.
    pub fn draw(&self, p: &Painter, rect: Rect, accent: Color32, t: f32) {
        self.draw_with(p, rect, Stroke::new(1.5, mix(NIGHT, accent, 0.34)), 3.0, t);
    }

    /// The same with walls of its own and a thread `thread` wide.
    pub fn draw_with(&self, p: &Painter, rect: Rect, wall: Stroke, thread: f32, t: f32) {
        let cell = (rect.width() / self.cols as f32).min(rect.height() / self.rows as f32);
        let size = vec2(cell * self.cols as f32, cell * self.rows as f32);
        let o = Rect::from_center_size(rect.center(), size).min;
        let at = |x: usize, y: usize| pos2(o.x + x as f32 * cell, o.y + y as f32 * cell);
        for y in 0..self.rows {
            for x in 0..self.cols {
                if self.right[y * self.cols + x] {
                    p.line_segment([at(x + 1, y), at(x + 1, y + 1)], wall);
                }
                if self.below[y * self.cols + x] {
                    p.line_segment([at(x, y + 1), at(x + 1, y + 1)], wall);
                }
            }
        }
        p.line_segment([at(0, 0), at(self.cols, 0)], wall);
        for y in 0..self.rows {
            if y != self.rows / 2 {
                p.line_segment([at(0, y), at(0, y + 1)], wall);
            }
        }
        let mid = |&(x, y): &(usize, usize)| at(x, y) + vec2(cell / 2.0, cell / 2.0);
        // From the gap in the outer wall: before it moves, its end is at the way in, not
        // alone outside the maze.
        let mut line: Vec<Pos2> = vec![at(0, self.rows / 2) + vec2(0.0, cell / 2.0)];
        line.extend(self.way.iter().map(mid));
        let total = (line.len() - 1) as f32 * t.clamp(0.0, 1.0);
        let whole = total as usize;
        let mut shown = line[..=whole.min(line.len() - 1)].to_vec();
        if let (Some(a), Some(b)) = (line.get(whole), line.get(whole + 1)) {
            shown.push(*a + (*b - *a) * total.fract());
        }
        let end = shown.last().copied().unwrap_or(line[0]);
        for s in shown.windows(2) {
            p.line_segment([s[0], s[1]], Stroke::new(thread, GOLD));
        }
        for q in &shown {
            p.circle_filled(*q, thread / 2.0, GOLD);
        }
        p.circle_filled(end, thread * 1.6, GOLD);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_is_always_a_way_to_the_centre() {
        for seed in 1..40 {
            let m = Maze::new(21, 13, seed);
            assert_eq!(m.way.first(), Some(&(0, 6)));
            assert_eq!(m.way.last(), Some(&(10, 6)));
            for w in m.way.windows(2) {
                let ((a, b), (c, d)) = (w[0], w[1]);
                assert_eq!(a.abs_diff(c) + b.abs_diff(d), 1);
                let open = if a != c {
                    !m.right[b * 21 + a.min(c)]
                } else {
                    !m.below[b.min(d) * 21 + a]
                };
                assert!(open, "the thread goes through a wall");
            }
        }
    }
}
