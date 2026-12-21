use std::ops::Range;

/// One caret and its selection. `head` is where the caret blinks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caret {
    pub anchor: usize,
    pub head: usize,
    /// The column that moving up and down tries to keep.
    pub goal: Option<usize>,
}

impl Caret {
    pub fn at(pos: usize) -> Self {
        Self::select(pos, pos)
    }

    pub fn select(anchor: usize, head: usize) -> Self {
        Self {
            anchor,
            head,
            goal: None,
        }
    }

    pub fn range(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    pub fn has_selection(&self) -> bool {
        self.anchor != self.head
    }
}

/// At least one caret, sorted, never overlapping.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Carets {
    list: Vec<Caret>,
    primary: usize,
}

impl Default for Carets {
    fn default() -> Self {
        Self::one(Caret::at(0))
    }
}

impl Carets {
    pub fn one(c: Caret) -> Self {
        Self {
            list: vec![c],
            primary: 0,
        }
    }

    /// The last caret of `list` becomes the primary one.
    pub fn many(list: Vec<Caret>) -> Self {
        let primary = list.len().saturating_sub(1);
        let mut all = Self { list, primary };
        all.tidy();
        all
    }

    pub fn primary(&self) -> Caret {
        self.list[self.primary]
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &Caret> {
        self.list.iter()
    }

    pub fn count(&self) -> usize {
        self.list.len()
    }

    pub fn add(&mut self, c: Caret) {
        self.list.push(c);
        self.primary = self.list.len() - 1;
        self.tidy();
    }

    /// Changes every caret, then merges the ones that met.
    pub fn map(&mut self, f: impl FnMut(Caret) -> Caret) {
        self.list = self.list.iter().copied().map(f).collect();
        self.tidy();
    }

    pub fn clamp(&mut self, len: usize) {
        self.map(|c| Caret {
            anchor: c.anchor.min(len),
            head: c.head.min(len),
            goal: c.goal,
        });
    }

    fn tidy(&mut self) {
        if self.list.is_empty() {
            self.list.push(Caret::at(0));
        }
        let main = self.list[self.primary.min(self.list.len() - 1)];
        self.list.sort_by_key(|c| (c.range().start, c.range().end));
        let mut out: Vec<Caret> = Vec::with_capacity(self.list.len());
        for c in self.list.drain(..) {
            if let Some(last) = out.last_mut() {
                let (a, b) = (last.range(), c.range());
                let touches = b.start < a.end || (b.start == a.end && (a.is_empty() || b.is_empty()));
                if touches {
                    let (from, to) = (a.start, a.end.max(b.end));
                    let backwards = if a.is_empty() { c } else { *last };
                    *last = if backwards.head < backwards.anchor {
                        Caret::select(to, from)
                    } else {
                        Caret::select(from, to)
                    };
                    if a == b {
                        last.goal = c.goal;
                    }
                    continue;
                }
            }
            out.push(c);
        }
        self.primary = out
            .iter()
            .position(|c| c.range().start <= main.head && main.head <= c.range().end)
            .unwrap_or(out.len() - 1);
        self.list = out;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn carets_that_meet_become_one() {
        let c = Carets::many(vec![Caret::select(5, 9), Caret::select(2, 6), Caret::at(20)]);
        assert_eq!(c.count(), 2);
        assert_eq!(c.iter().next().map(Caret::range), Some(2..9));
        assert_eq!(c.primary().head, 20);
    }

    #[test]
    fn selections_side_by_side_stay_apart() {
        let c = Carets::many(vec![Caret::select(0, 3), Caret::select(3, 6)]);
        assert_eq!(c.count(), 2);
    }
}
