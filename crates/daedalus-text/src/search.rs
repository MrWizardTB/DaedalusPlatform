//! Finding plain text.

use std::ops::Range;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub case: bool,
    pub words: bool,
}

/// Every match of `what` in `text`, in bytes, up to `max`.
pub fn find_all(text: &str, what: &str, o: Options, max: usize) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    if what.is_empty() {
        return out;
    }
    let first = fold(what.chars().next().unwrap_or_default(), o.case);
    let mut from = 0;
    while from < text.len() && out.len() < max {
        let Some(at) = text[from..].char_indices().find(|(_, c)| fold(*c, o.case) == first) else {
            break;
        };
        let start = from + at.0;
        match matches_at(&text[start..], what, o.case) {
            Some(len) if !o.words || is_word(text, start..start + len) => {
                out.push(start..start + len);
                from = start + len;
            }
            _ => from = start + at.1.len_utf8(),
        }
    }
    out
}

fn fold(c: char, case: bool) -> char {
    if case {
        return c;
    }
    let mut low = c.to_lowercase();
    match (low.next(), low.next()) {
        (Some(l), None) => l,
        _ => c,
    }
}

fn matches_at(text: &str, what: &str, case: bool) -> Option<usize> {
    let mut have = text.char_indices();
    for w in what.chars() {
        let (_, c) = have.next()?;
        if fold(c, case) != fold(w, case) {
            return None;
        }
    }
    Some(have.next().map_or(text.len(), |(i, _)| i))
}

fn is_word(text: &str, r: Range<usize>) -> bool {
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    !word(text[..r.start].chars().next_back()) && !word(text[r.end..].chars().next())
}

/// How well `query` fits `name` when typed as an abbreviation ("mw" fits
/// "MainWindow"). Higher is better; `None` if it does not fit. Also returns
/// the characters that matched.
pub fn fuzzy(query: &str, name: &str) -> Option<(i32, Vec<usize>)> {
    let q: Vec<char> = query.chars().filter(|c| !c.is_whitespace()).collect();
    if q.is_empty() {
        return Some((0, Vec::new()));
    }
    let n: Vec<char> = name.chars().collect();
    let low = |c: char| fold(c, false);
    // The whole text in one piece beats everything else.
    if let Some(at) =
        (0..n.len()).find(|&i| i + q.len() <= n.len() && q.iter().zip(&n[i..]).all(|(a, b)| low(*a) == low(*b)))
    {
        let start = if at == 0 {
            120
        } else if starts_word(&n, at) {
            80
        } else {
            40
        };
        let same = i32::from(q.len() == n.len()) * 60;
        return Some((start + same - n.len() as i32 / 4, (at..at + q.len()).collect()));
    }
    // Otherwise each letter goes on from the one before or starts a word, as
    // in "gtsy" for "Go to Symbol"; a letter in the middle of a word does not
    // count ("tot" is not in "Duplicate Line or Selection").
    let mut seen = vec![None; (q.len() + 1) * (n.len() + 1)];
    best_humps(&q, &n, 0, 0, &mut seen).map(|(score, mut hits)| {
        hits.reverse();
        (score - n.len() as i32 / 4, hits)
    })
}

type Placed = Option<(i32, Vec<usize>)>;

/// The best way to place `q[qi..]` from `n[from..]`; the hits come last first.
/// Each answer is kept in `seen`, so long names cost little.
fn best_humps(q: &[char], n: &[char], qi: usize, from: usize, seen: &mut Vec<Option<Placed>>) -> Placed {
    let Some(&c) = q.get(qi) else {
        return Some((0, Vec::with_capacity(q.len())));
    };
    let slot = qi * (n.len() + 1) + from;
    if let Some(done) = &seen[slot] {
        return done.clone();
    }
    let low = |c: char| fold(c, false);
    let mut best: Option<(i32, Vec<usize>)> = None;
    // Few places are tried: the next letter, and the word starts after it.
    let mut tries = 0;
    for k in from..n.len() {
        if low(n[k]) != low(c) {
            continue;
        }
        let goes_on = qi > 0 && k == from;
        if !goes_on && !starts_word(n, k) {
            continue;
        }
        tries += 1;
        if tries > 8 {
            break;
        }
        if let Some((rest, mut hits)) = best_humps(q, n, qi + 1, k + 1, seen) {
            let here = if goes_on { 6 } else { 10 } + i32::from(k == 0) * 4;
            if best.as_ref().is_none_or(|b| rest + here > b.0) {
                hits.push(k);
                best = Some((rest + here, hits));
            }
        }
    }
    seen[slot] = Some(best.clone());
    best
}

fn starts_word(n: &[char], i: usize) -> bool {
    i == 0 || !n[i - 1].is_alphanumeric() || (n[i].is_uppercase() && !n[i - 1].is_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_with_and_without_case_and_words() {
        let t = "Item item items İtem";
        let all = |case, words| find_all(t, "item", Options { case, words }, 99).len();
        assert_eq!(all(false, false), 3);
        assert_eq!(all(true, false), 2);
        assert_eq!(all(false, true), 2);
        assert_eq!(find_all("aaaa", "aa", Options::default(), 9), vec![0..2, 2..4]);
    }

    #[test]
    fn short_names_find_long_ones() {
        let best = |q: &str, names: &[&str]| {
            names
                .iter()
                .filter_map(|n| fuzzy(q, n).map(|s| (s.0, n.to_string())))
                .max()
                .map(|s| s.1)
        };
        assert_eq!(
            best("mw", &["format.rs", "MainWindow.ts"]).as_deref(),
            Some("MainWindow.ts")
        );
        assert_eq!(
            best("app", &["wrapper.ts", "app.ts", "apps.json"]).as_deref(),
            Some("app.ts")
        );
        assert!(fuzzy("xyz", "main").is_none());
        assert!(fuzzy("tot", "Duplicate Line or Selection").is_none());
        assert!(fuzzy("tot", "Toggle Breakpoint").is_none());
        assert_eq!(fuzzy("gtsy", "Go to Symbol").map(|f| f.1), Some(vec![0, 3, 6, 7]));
        assert_eq!(fuzzy("cpi", "CartPageItem.tsx").map(|f| f.1), Some(vec![0, 4, 8]));
        assert!(fuzzy("tot", "Go to Symbol in This File").is_some());
        let long = "a ".repeat(400);
        assert!(fuzzy(&"a".repeat(60), &long).is_some());
    }
}
