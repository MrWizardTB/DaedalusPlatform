//! Colours, structure, folds and growing selections from a syntax tree.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use daedalus_text::{Buffer, Change, Rope};
use tree_sitter::{InputEdit, Node, Parser, Point, Query, QueryCursor, StreamingIterator, Tree};

use crate::ext::{Language, Registry};

/// What a piece of code is, for its colour.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Token {
    #[default]
    Text,
    Keyword,
    String,
    Escape,
    Number,
    Comment,
    Function,
    Type,
    Constant,
    Property,
    Variable,
    Parameter,
    Tag,
    Attribute,
    Operator,
    Punctuation,
    Heading,
    Link,
    Strong,
    Emphasis,
}

impl Token {
    fn from_capture(name: &str) -> Option<Self> {
        let mut parts = name.split('.');
        let first = parts.next()?;
        let second = parts.next().unwrap_or_default();
        Some(match first {
            "keyword" | "conditional" | "repeat" | "include" | "storageclass" => Self::Keyword,
            "string" if matches!(second, "escape" | "special" | "regex") => Self::Escape,
            "string" | "character" => Self::String,
            "escape" => Self::Escape,
            "number" | "float" => Self::Number,
            "boolean" => Self::Keyword,
            "comment" => Self::Comment,
            "function" | "method" | "constructor" if second != "builtin" => Self::Function,
            "function" => Self::Function,
            "type" | "class" | "namespace" | "module" => Self::Type,
            "constant" if second == "builtin" => Self::Keyword,
            "constant" => Self::Constant,
            "property" | "field" => Self::Property,
            "variable" if second == "builtin" => Self::Keyword,
            "variable" if second == "parameter" => Self::Parameter,
            "variable" => Self::Variable,
            "parameter" => Self::Parameter,
            "tag" if second == "error" => return None,
            "tag" => Self::Tag,
            "attribute" => Self::Attribute,
            "operator" => Self::Operator,
            "punctuation" => Self::Punctuation,
            "text" | "markup" => match second {
                "title" | "heading" => Self::Heading,
                "literal" | "raw" => Self::String,
                "uri" | "reference" | "link" => Self::Link,
                "strong" => Self::Strong,
                "emphasis" | "italic" => Self::Emphasis,
                _ => return None,
            },
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemKind {
    Function,
    Method,
    Class,
    Interface,
    Enum,
    Type,
    Variable,
    Field,
    Element,
    Heading,
    Rule,
}

impl ItemKind {
    fn from_capture(name: &str) -> Option<Self> {
        Some(match name {
            "function" => Self::Function,
            "method" => Self::Method,
            "class" => Self::Class,
            "interface" => Self::Interface,
            "enum" => Self::Enum,
            "type" => Self::Type,
            "variable" => Self::Variable,
            "field" => Self::Field,
            "element" => Self::Element,
            "heading" => Self::Heading,
            "rule" => Self::Rule,
            _ => return None,
        })
    }

    /// The icon that stands for it.
    pub fn icon(self) -> &'static str {
        match self {
            Self::Function => "function",
            Self::Method => "method",
            Self::Class => "class",
            Self::Interface => "interface",
            Self::Enum => "enum",
            Self::Type => "type",
            Self::Variable => "variable",
            Self::Field => "field",
            Self::Element => "element",
            Self::Heading => "heading",
            Self::Rule => "rule",
        }
    }
}

/// Something with a name in the Structure window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub name: String,
    pub kind: ItemKind,
    pub depth: usize,
    /// Characters: the whole thing, and where its name begins.
    pub range: Range<usize>,
    pub at: usize,
}

/// A language ready to be used; its queries are compiled once.
struct Compiled {
    language: Arc<Language>,
    grammar: tree_sitter::Language,
    highlights: Query,
    tokens: Vec<Option<Token>>,
    injections: Option<Query>,
    outline: Option<Query>,
}

/// The languages of the running IDE.
pub struct Syntaxes {
    by_id: HashMap<&'static str, Arc<Compiled>>,
    /// Queries that do not fit their grammar. Tests want this empty.
    pub problems: Vec<String>,
}

impl Syntaxes {
    pub fn new(registry: &Registry) -> Self {
        let mut by_id = HashMap::new();
        let mut problems = Vec::new();
        for l in &registry.languages {
            let Some(grammar) = l.grammar.clone() else { continue };
            let mut query = |what: &str, text: &str| match Query::new(&grammar, text) {
                Ok(q) => Some(q),
                Err(e) => {
                    problems.push(format!("{} {what}: {e}", l.id));
                    None
                }
            };
            let Some(highlights) = query("highlights", &l.highlights) else {
                continue;
            };
            let tokens = highlights
                .capture_names()
                .iter()
                .map(|n| Token::from_capture(n))
                .collect();
            let injections = Some(&l.injections)
                .filter(|q| !q.is_empty())
                .and_then(|q| query("injections", q));
            let outline = Some(&l.outline)
                .filter(|q| !q.is_empty())
                .and_then(|q| query("outline", q));
            by_id.insert(
                l.id,
                Arc::new(Compiled {
                    language: l.clone(),
                    grammar,
                    highlights,
                    tokens,
                    injections,
                    outline,
                }),
            );
        }
        Self { by_id, problems }
    }

    /// A tree for `buffer`; `None` for languages without a grammar.
    pub fn parse(&self, language: &str, buffer: &Buffer) -> Option<Syntax> {
        let compiled = self.by_id.get(language)?.clone();
        let mut parser = Parser::new();
        parser.set_language(&compiled.grammar).ok()?;
        let tree = parse(&mut parser, buffer.rope(), None)?;
        let mut s = Syntax {
            parser,
            layers: vec![Layer { compiled, tree }],
        };
        s.inject(self, buffer.rope());
        Some(s)
    }
}

struct Layer {
    compiled: Arc<Compiled>,
    tree: Tree,
}

/// The trees of one file: its own language first, then the ones inside it.
pub struct Syntax {
    parser: Parser,
    layers: Vec<Layer>,
}

fn parse(parser: &mut Parser, rope: &Rope, old: Option<&Tree>) -> Option<Tree> {
    let len = rope.len_bytes();
    let mut read = |byte: usize, _: Point| -> &[u8] {
        if byte >= len {
            return &[];
        }
        let (chunk, start, _, _) = rope.chunk_at_byte(byte);
        &chunk.as_bytes()[byte - start..]
    };
    parser.parse_with_options(&mut read, old, None)
}

/// Lets queries look at the text of a node.
fn text_of<'a>(rope: &'a Rope) -> impl FnMut(Node<'_>) -> Box<dyn Iterator<Item = &'a [u8]> + 'a> {
    move |n| Box::new(rope.byte_slice(n.byte_range()).chunks().map(str::as_bytes))
}

fn point((row, column): (usize, usize)) -> Point {
    Point { row, column }
}

impl Syntax {
    /// Follows the edits that led to `rope`.
    pub fn update(&mut self, all: &Syntaxes, rope: &Rope, changes: &[Change]) {
        if changes.is_empty() {
            return;
        }
        let Some(main) = self.layers.first_mut() else { return };
        for c in changes {
            main.tree.edit(&InputEdit {
                start_byte: c.start_byte,
                old_end_byte: c.old_end_byte,
                new_end_byte: c.new_end_byte,
                start_position: point(c.start),
                old_end_position: point(c.old_end),
                new_end_position: point(c.new_end),
            });
        }
        self.parser.set_included_ranges(&[]).ok();
        if self.parser.set_language(&main.compiled.grammar).is_ok()
            && let Some(t) = parse(&mut self.parser, rope, Some(&main.tree))
        {
            main.tree = t;
        }
        self.inject(all, rope);
    }

    /// Parses the other languages inside this one, two levels deep.
    fn inject(&mut self, all: &Syntaxes, rope: &Rope) {
        self.layers.truncate(1);
        let mut from = 0;
        for _ in 0..2 {
            let end = self.layers.len();
            let mut found: Vec<(String, tree_sitter::Range)> = Vec::new();
            for l in &self.layers[from..end] {
                let Some(q) = &l.compiled.injections else { continue };
                let mut cursor = QueryCursor::new();
                let mut m = cursor.matches(q, l.tree.root_node(), text_of(rope));
                while let Some(m) = m.next() {
                    let mut lang = q
                        .property_settings(m.pattern_index)
                        .iter()
                        .find(|p| &*p.key == "injection.language")
                        .and_then(|p| p.value.as_ref().map(ToString::to_string));
                    let mut content = None;
                    for c in m.captures() {
                        match q.capture_names()[c.index as usize] {
                            "injection.language" => {
                                lang = Some(rope.byte_slice(c.node.byte_range()).to_string());
                            }
                            "injection.content" => content = Some(c.node.range()),
                            _ => {}
                        }
                    }
                    if let (Some(l), Some(r)) = (lang, content) {
                        found.push((l.trim().to_lowercase(), r));
                    }
                }
            }
            from = end;
            // One tree for all pieces of an embedded language, else one each.
            let mut groups: Vec<(Arc<Compiled>, Vec<tree_sitter::Range>)> = Vec::new();
            for (name, range) in found {
                let hit = all.by_id.get(name.as_str()).or_else(|| {
                    all.by_id
                        .values()
                        .find(|c| c.language.extensions.contains(&name.as_str()))
                });
                let Some(c) = hit.filter(|_| range.start_byte < range.end_byte) else {
                    continue;
                };
                match groups.iter_mut().find(|g| c.language.embedded && Arc::ptr_eq(&g.0, c)) {
                    Some(g) => g.1.push(range),
                    None => groups.push((c.clone(), vec![range])),
                }
            }
            for (compiled, mut ranges) in groups {
                ranges.sort_by_key(|r| r.start_byte);
                ranges.dedup_by(|b, a| b.start_byte < a.end_byte);
                if self.parser.set_language(&compiled.grammar).is_err()
                    || self.parser.set_included_ranges(&ranges).is_err()
                {
                    continue;
                }
                if let Some(tree) = parse(&mut self.parser, rope, None) {
                    self.layers.push(Layer { compiled, tree });
                }
            }
        }
        self.parser.set_included_ranges(&[]).ok();
    }

    /// The tokens between two bytes, side by side, without gaps for text.
    pub fn tokens(&self, rope: &Rope, bytes: Range<usize>) -> Vec<(Range<usize>, Token)> {
        let mut paint = vec![Token::Text; bytes.len()];
        for l in &self.layers {
            let root = l.tree.root_node();
            if root.end_byte() <= bytes.start || root.start_byte() >= bytes.end {
                continue;
            }
            let mut cursor = QueryCursor::new();
            cursor.set_byte_range(bytes.clone());
            let mut found: Vec<(usize, usize, usize, Token)> = Vec::new();
            let mut m = cursor.matches(&l.compiled.highlights, root, text_of(rope));
            while let Some(m) = m.next() {
                for c in m.captures() {
                    if let Some(t) = l.compiled.tokens[c.index as usize] {
                        let r = c.node.byte_range();
                        found.push((r.start, usize::MAX - r.end, m.pattern_index, t));
                    }
                }
            }
            // Outer before inner, and later patterns win on the same node.
            found.sort_by_key(|f| (f.0, f.1, f.2));
            for (s, e, _, t) in found {
                let e = (usize::MAX - e).min(bytes.end);
                let s = s.max(bytes.start);
                if s < e {
                    paint[s - bytes.start..e - bytes.start].fill(t);
                }
            }
        }
        let mut out: Vec<(Range<usize>, Token)> = Vec::new();
        for (i, t) in paint.into_iter().enumerate() {
            let at = bytes.start + i;
            match out.last_mut() {
                Some(l) if l.1 == t && l.0.end == at => l.0.end = at + 1,
                _ => out.push((at..at + 1, t)),
            }
        }
        out
    }

    /// The language at a byte (JavaScript inside HTML, for example).
    pub fn language_at(&self, byte: usize) -> Option<&Arc<Language>> {
        let holds = |l: &&Layer| {
            let inside = l
                .tree
                .included_ranges()
                .iter()
                .any(|r| r.start_byte <= byte && byte <= r.end_byte);
            inside && !l.compiled.language.embedded
        };
        self.layers
            .iter()
            .rev()
            .find(holds)
            .or(self.layers.first())
            .map(|l| &l.compiled.language)
    }

    pub fn has_errors(&self) -> bool {
        self.layers.first().is_some_and(|l| l.tree.root_node().has_error())
    }

    /// The named things of the file, in order.
    pub fn outline(&self, rope: &Rope) -> Vec<Item> {
        let mut out = Vec::new();
        for l in &self.layers {
            let Some(q) = &l.compiled.outline else { continue };
            let names = q.capture_names();
            let mut cursor = QueryCursor::new();
            let mut m = cursor.matches(q, l.tree.root_node(), text_of(rope));
            while let Some(m) = m.next() {
                let mut item = None;
                let mut name = None;
                for c in m.captures() {
                    let cap = names[c.index as usize];
                    if cap == "name" {
                        name = Some(c.node);
                    } else if let Some(k) = ItemKind::from_capture(cap) {
                        item = Some((k, c.node));
                    }
                }
                let (Some((kind, node)), Some(n)) = (item, name) else {
                    continue;
                };
                let text = rope.byte_slice(n.byte_range()).to_string();
                let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
                out.push(Item {
                    name: text.chars().take(120).collect(),
                    kind,
                    depth: 0,
                    range: rope.byte_to_char(node.start_byte())..rope.byte_to_char(node.end_byte()),
                    at: rope.byte_to_char(n.start_byte()),
                });
            }
        }
        out.sort_by_key(|i| (i.range.start, usize::MAX - i.range.end));
        out.dedup_by(|b, a| a.at == b.at);
        let mut open: Vec<usize> = Vec::new();
        for i in &mut out {
            while open.last().is_some_and(|e| *e <= i.range.start) {
                open.pop();
            }
            i.depth = open.len();
            open.push(i.range.end);
        }
        out
    }

    /// First and last line of everything that can be folded.
    pub fn folds(&self) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        for l in &self.layers {
            let kinds = l.compiled.language.folds;
            let mut cursor = l.tree.walk();
            let mut down = true;
            loop {
                let n = cursor.node();
                if down {
                    let (a, b) = (n.start_position().row, n.end_position().row);
                    if b > a && kinds.contains(&n.kind()) {
                        out.push((a, b));
                    }
                    if b > a && cursor.goto_first_child() {
                        continue;
                    }
                }
                if cursor.goto_next_sibling() {
                    down = true;
                } else if cursor.goto_parent() {
                    down = false;
                } else {
                    break;
                }
            }
        }
        out.sort_by_key(|f| (f.0, usize::MAX - f.1));
        out.dedup_by_key(|f| f.0);
        out
    }

    /// The next larger piece of code around `range` (characters).
    pub fn grow(&self, rope: &Rope, range: Range<usize>) -> Option<Range<usize>> {
        let (s, e) = (rope.char_to_byte(range.start), rope.char_to_byte(range.end));
        for l in self.layers.iter().rev() {
            let ranges = l.tree.included_ranges();
            if !ranges.iter().any(|r| r.start_byte <= s && e <= r.end_byte) {
                continue;
            }
            let mut n = l.tree.root_node().descendant_for_byte_range(s, e);
            while let Some(node) = n {
                let r = node.byte_range();
                // Inside the quotes or brackets first.
                if node.child_count() >= 2
                    && let (Some(a), Some(b)) = (node.child(0), node.child(node.child_count() - 1))
                    && a.byte_range().len() == 1
                    && b.byte_range().len() == 1
                    && a.end_byte() <= s
                    && e <= b.start_byte()
                    && (a.end_byte() < s || e < b.start_byte())
                {
                    return Some(rope.byte_to_char(a.end_byte())..rope.byte_to_char(b.start_byte()));
                }
                if r.start < s || r.end > e {
                    return Some(rope.byte_to_char(r.start.min(s))..rope.byte_to_char(r.end.max(e)));
                }
                n = node.parent();
            }
        }
        None
    }

    /// Is this byte in a comment or in text between quotes?
    pub fn is_quiet(&self, byte: usize) -> bool {
        self.layers.iter().rev().any(|l| {
            let n = l.tree.root_node().descendant_for_byte_range(byte, byte);
            n.is_some_and(|n| n.kind().contains("comment") || n.kind().contains("string"))
        })
    }
}
