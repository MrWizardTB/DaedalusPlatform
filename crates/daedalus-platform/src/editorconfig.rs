//! `.editorconfig` files: what they say for a file, and changing one property in
//! one section while keeping the rest of the file as it was (comments too).
//! See <https://spec.editorconfig.org>.

use std::collections::BTreeMap;
use std::path::Path;

pub const FILE: &str = ".editorconfig";

/// The properties for one file, from every `.editorconfig` above it, nearest last.
/// Names and values are in small letters, as the specification says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Style(pub BTreeMap<String, String>);

impl Style {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).map(String::as_str).filter(|v| *v != "unset")
    }

    /// One level of indentation, if the files say.
    pub fn indent(&self) -> Option<String> {
        match self.get("indent_style")? {
            "tab" => Some("\t".into()),
            "space" => {
                let n: usize = self
                    .get("indent_size")
                    .filter(|v| *v != "tab")
                    .or(self.get("tab_width"))?
                    .parse()
                    .ok()?;
                (1..=16).contains(&n).then(|| " ".repeat(n))
            }
            _ => None,
        }
    }

    /// How wide a tab is drawn and given to formatters.
    pub fn tab_width(&self) -> Option<usize> {
        self.get("tab_width")
            .or(self.get("indent_size").filter(|v| *v != "tab"))?
            .parse()
            .ok()
    }

    pub fn flag(&self, key: &str) -> Option<bool> {
        match self.get(key)? {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        }
    }
}

/// What the `.editorconfig` files above `path` say for it.
pub fn style_of(path: &Path) -> Style {
    let mut files = Vec::new();
    for dir in path.ancestors().skip(1) {
        let Ok(text) = std::fs::read_to_string(dir.join(FILE)) else {
            continue;
        };
        let root = is_root(&text);
        files.push((dir.to_path_buf(), text));
        if root {
            break;
        }
    }
    let mut style = BTreeMap::new();
    // The farthest first, so nearer files win.
    for (dir, text) in files.iter().rev() {
        let Ok(rel) = path.strip_prefix(dir) else { continue };
        let rel = rel.to_string_lossy().replace('\\', "/");
        for (glob, props) in sections(text) {
            if matches(&glob, &rel) {
                for (k, v) in props {
                    style.insert(k, v);
                }
            }
        }
    }
    Style(style)
}

fn is_root(text: &str) -> bool {
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with('[') {
            return false;
        }
        if let Some((k, v)) = pair(l)
            && k == "root"
        {
            return v == "true";
        }
    }
    false
}

/// `key = value`, without comments; names and values in small letters.
fn pair(line: &str) -> Option<(String, String)> {
    let l = line.trim();
    if l.is_empty() || l.starts_with(['#', ';']) || l.starts_with('[') {
        return None;
    }
    let (k, v) = l.split_once(['=', ':'])?;
    let k = k.trim().to_lowercase();
    let v = v.trim();
    // A comment may follow the value after a blank.
    let v = v.split(" #").next().unwrap_or(v).split(" ;").next().unwrap_or(v).trim();
    let v = if k == "charset"
        || k.ends_with("_style")
        || k.ends_with("_type")
        || v.parse::<f64>().is_ok()
        || ["true", "false", "unset"].contains(&v.to_lowercase().as_str())
    {
        v.to_lowercase()
    } else {
        v.to_string()
    };
    Some((k, v))
}

/// The sections of a file, each with its properties.
fn sections(text: &str) -> Vec<(String, Vec<(String, String)>)> {
    let mut out: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for line in text.lines() {
        let l = line.trim();
        if let Some(glob) = l.strip_prefix('[').and_then(|g| g.strip_suffix(']')) {
            out.push((glob.to_string(), Vec::new()));
        } else if let (Some(p), Some(last)) = (pair(l), out.last_mut()) {
            last.1.push(p);
        }
    }
    out
}

/// Does a section's glob take a path (relative to the file, with `/`)?
pub fn matches(glob: &str, path: &str) -> bool {
    let glob = glob.trim();
    // Without a slash it is a name anywhere; with one, from the file's folder.
    let glob = if glob.contains('/') {
        glob.trim_start_matches('/').to_string()
    } else {
        format!("**/{glob}")
    };
    expand_braces(&glob)
        .iter()
        .any(|g| glob_match(g.as_bytes(), path.as_bytes()))
}

/// `{a,b}` made into one glob for each; `{1..3}` stays as it is (rare).
fn expand_braces(glob: &str) -> Vec<String> {
    let Some(open) = glob.find('{') else {
        return vec![glob.to_string()];
    };
    let mut depth = 0;
    let mut close = None;
    for (i, c) in glob[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(open + i);
                    break;
                }
            }
            _ => {}
        }
    }
    let Some(close) = close else {
        return vec![glob.to_string()];
    };
    let inner = &glob[open + 1..close];
    let mut parts = Vec::new();
    let (mut depth, mut from) = (0, 0);
    for (i, c) in inner.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(&inner[from..i]);
                from = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&inner[from..]);
    if parts.len() == 1 {
        // "{single}" is taken as it is written, braces and all.
        return expand_braces(&format!("{}\u{0}{}\u{0}{}", &glob[..open], inner, &glob[close + 1..]))
            .into_iter()
            .map(|g| g.replacen('\u{0}', "{", 1).replacen('\u{0}', "}", 1))
            .collect();
    }
    let (head, tail) = (&glob[..open], &glob[close + 1..]);
    parts
        .into_iter()
        .flat_map(|p| expand_braces(&format!("{head}{p}{tail}")))
        .collect()
}

fn glob_match(g: &[u8], p: &[u8]) -> bool {
    match g.first() {
        None => p.is_empty(),
        Some(b'*') if g.get(1) == Some(&b'*') => {
            let rest = &g[2..];
            // "**/" also takes no folder at all.
            if rest.first() == Some(&b'/') && glob_match(&rest[1..], p) {
                return true;
            }
            (0..=p.len()).any(|i| glob_match(rest, &p[i..]))
        }
        Some(b'*') => {
            let rest = &g[1..];
            for i in 0..=p.len() {
                if glob_match(rest, &p[i..]) {
                    return true;
                }
                if p.get(i) == Some(&b'/') {
                    break;
                }
            }
            false
        }
        Some(b'?') => p.first().is_some_and(|c| *c != b'/') && glob_match(&g[1..], &p[1..]),
        Some(b'[') => {
            let Some(end) = g.iter().position(|c| *c == b']').filter(|e| *e > 1) else {
                return p.first() == Some(&b'[') && glob_match(&g[1..], &p[1..]);
            };
            let set = &g[1..end];
            let (not, set) = match set.first() {
                Some(b'!' | b'^') => (true, &set[1..]),
                _ => (false, set),
            };
            let Some(&c) = p.first() else { return false };
            let mut hit = false;
            let mut i = 0;
            while i < set.len() {
                if i + 2 < set.len() && set[i + 1] == b'-' {
                    hit |= set[i] <= c && c <= set[i + 2];
                    i += 3;
                } else {
                    hit |= set[i] == c;
                    i += 1;
                }
            }
            hit != not && c != b'/' && glob_match(&g[end + 1..], &p[1..])
        }
        Some(b'\\') if g.len() > 1 => p.first() == Some(&g[1]) && glob_match(&g[2..], &p[1..]),
        Some(c) => p.first() == Some(c) && glob_match(&g[1..], &p[1..]),
    }
}

/// What one section of a file says, by its glob written exactly so.
pub fn section(text: &str, glob: &str) -> BTreeMap<String, String> {
    sections(text)
        .into_iter()
        .filter(|(g, _)| g == glob)
        .flat_map(|(_, p)| p)
        .collect()
}

/// The text with `key` set to `value` in the section `[glob]` (`None` takes it out).
/// Everything else stays as it was; a missing section is added at the end, and a new
/// file says it is the root.
pub fn set(text: &str, glob: &str, key: &str, value: Option<&str>) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    if lines.iter().all(|l| l.trim().is_empty()) {
        lines = vec!["root = true".into()];
    }
    let header = format!("[{glob}]");
    let start = lines.iter().position(|l| l.trim() == header);
    match start {
        Some(s) => {
            let end = lines[s + 1..]
                .iter()
                .position(|l| l.trim().starts_with('['))
                .map_or(lines.len(), |e| s + 1 + e);
            let at = (s + 1..end).find(|&i| pair(&lines[i]).is_some_and(|(k, _)| k == key));
            match (at, value) {
                (Some(i), Some(v)) => lines[i] = format!("{key} = {v}"),
                (Some(i), None) => {
                    lines.remove(i);
                }
                (None, Some(v)) => {
                    // After the section's last property, before the blank lines.
                    let mut i = end;
                    while i > s + 1 && lines[i - 1].trim().is_empty() {
                        i -= 1;
                    }
                    lines.insert(i, format!("{key} = {v}"));
                }
                (None, None) => {}
            }
        }
        None => {
            if let Some(v) = value {
                if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                    lines.push(String::new());
                }
                lines.push(header);
                lines.push(format!("{key} = {v}"));
            }
        }
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs_take_the_paths_the_specification_says() {
        assert!(matches("*", "a.js"));
        assert!(matches("*", "src/a.js"), "no slash: a name anywhere");
        assert!(matches("*.{js,ts}", "src/deep/a.ts"));
        assert!(!matches("*.{js,ts}", "a.css"));
        assert!(matches("src/*.js", "src/a.js"));
        assert!(!matches("src/*.js", "src/x/a.js"), "* does not cross folders");
        assert!(matches("src/**.js", "src/x/a.js"));
        assert!(matches("lib/**/*.js", "lib/a.js"));
        assert!(matches("[Mm]akefile", "Makefile"));
        assert!(matches("{package.json,.travis.yml}", "package.json"));
        assert!(matches("*.{json,{yml,yaml}}", "a.yaml"));
    }

    #[test]
    fn nearer_files_and_later_sections_win_and_root_stops() {
        let d = std::env::temp_dir().join(format!("daedalus-editorconfig-{}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        let top = d.as_path();
        std::fs::create_dir_all(top.join("p/src")).expect("m");
        std::fs::write(top.join(FILE), "[*]\nindent_style = tab\nmax_line_length = 77\n").expect("w");
        std::fs::write(
            top.join("p").join(FILE),
            "root = true\n# mine\n[*]\nindent_style = space\nindent_size = 4\n\n[*.js]\nindent_size = 2\nquote_type = single\n",
        )
        .expect("w");
        let s = style_of(&top.join("p/src/a.js"));
        assert_eq!(s.indent().as_deref(), Some("  "));
        assert_eq!(s.get("quote_type"), Some("single"));
        assert_eq!(s.get("max_line_length"), None, "root = true stops the search");
        assert_eq!(style_of(&top.join("p/a.css")).indent().as_deref(), Some("    "));
        assert_eq!(style_of(&top.join("q.css")).indent().as_deref(), Some("\t"));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn setting_a_property_keeps_the_rest_of_the_file() {
        let text = "root = true\n\n# Shared\n[*]\nindent_style = space # ours\nindent_size = 4\n\n[*.md]\ntrim_trailing_whitespace = false\n";
        let t = set(text, "*", "indent_size", Some("2"));
        assert!(t.contains("# Shared") && t.contains("indent_size = 2") && t.contains("[*.md]"));
        assert_eq!(section(&t, "*").get("indent_style").map(String::as_str), Some("space"));
        let t = set(&t, "*.md", "max_line_length", Some("100"));
        assert_eq!(section(&t, "*.md").len(), 2);
        assert!(t.find("max_line_length").expect("m") > t.find("[*.md]").expect("s"));
        let t = set(&t, "*", "indent_size", None);
        assert!(!section(&t, "*").contains_key("indent_size"));
        let t = set(&t, "*.{js,ts}", "quote_type", Some("single"));
        assert!(t.ends_with("[*.{js,ts}]\nquote_type = single\n"));
        assert_eq!(
            set("", "*", "indent_style", Some("tab")),
            "root = true\n\n[*]\nindent_style = tab\n"
        );
    }
}
