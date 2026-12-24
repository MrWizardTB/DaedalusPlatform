//! The extension points: what a plugin can add to the platform.
//!
//! The windows have their own list in `daedalus_ui::ext`, which contains
//! this one.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::env::Env;
use crate::project::Project;

/// A language: how its files are found, coloured, outlined and written.
#[derive(Clone, Default)]
pub struct Language {
    /// Short and stable; also the id language servers get.
    pub id: &'static str,
    pub name: &'static str,
    /// Without the dot.
    pub extensions: &'static [&'static str],
    /// Whole file names, such as "Makefile".
    pub file_names: &'static [&'static str],
    pub grammar: Option<tree_sitter::Language>,
    /// Colours of one line in bytes, for small formats. With a grammar beside it, the
    /// lexer still colours and the grammar gives the outline and folds.
    pub lexer: Option<Lexer>,
    /// Queries with the usual capture names (`@keyword`, `@string`, …).
    pub highlights: String,
    /// Other languages inside this one.
    pub injections: String,
    /// `@name` inside an item captured by its kind (`@function`, `@class`, …).
    pub outline: String,
    /// Node kinds that can be folded.
    pub folds: &'static [&'static str],
    /// Only ever part of another language; all its pieces are read as one text.
    pub embedded: bool,
    pub line_comment: Option<&'static str>,
    pub block_comment: Option<(&'static str, &'static str)>,
    /// Closed on their own when typed; empty means the usual brackets.
    pub pairs: &'static [(char, char)],
    /// Spaces of one level; 0 means a tab.
    pub indent: usize,
    /// Words offered when no language server answers.
    pub keywords: &'static [&'static str],
    pub icon: Option<FileIcon>,
    /// Text to add behind the caret after typing a character: closing tags.
    /// The caret goes to a `|` in it.
    /// Gets the file up to the caret, with the character.
    pub on_type: Option<fn(before: &str, typed: char) -> Option<String>>,
    /// Is a new line after this text one level deeper? Brackets always are.
    pub opens: Option<fn(line: &str) -> bool>,
    /// Tab after an abbreviation: how many characters it replaces, and the
    /// new text with `|` where the caret goes. Gets the line up to the caret.
    pub expand: Option<Expand>,
}

/// Gets one line, without its end.
pub type Lexer = fn(line: &str) -> Vec<(std::ops::Range<usize>, crate::syntax::Token)>;

/// Gets the line up to the caret.
pub type Expand = fn(line: &str) -> Option<(usize, String)>;

/// An SVG for light and one for dark themes.
#[derive(Clone, Copy, Debug)]
pub struct FileIcon {
    pub key: &'static str,
    pub light: &'static [u8],
    pub dark: &'static [u8],
}

/// Files that get an icon without being a language of their own.
#[derive(Clone, Copy)]
pub struct FileType {
    pub extensions: &'static [&'static str],
    pub file_names: &'static [&'static str],
    /// Names with a `*` at the start or the end: `*.test.ts`, `.env.*`.
    pub patterns: &'static [&'static str],
    pub icon: FileIcon,
}

/// Does a file name fit a pattern with `*` at its start, its end or both?
pub fn fits(pattern: &str, name: &str) -> bool {
    match (pattern.strip_prefix('*'), pattern.strip_suffix('*')) {
        (Some(end), _) if end.ends_with('*') => name.contains(end.trim_end_matches('*')),
        (Some(end), _) => name.ends_with(end) && name.len() > end.len(),
        (None, Some(start)) => name.starts_with(start) && name.len() > start.len(),
        (None, None) => name == pattern,
    }
}

/// A program and how to start it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Launch {
    pub program: PathBuf,
    pub args: Vec<String>,
    /// The project folder if empty.
    #[serde(default)]
    pub dir: PathBuf,
    #[serde(default)]
    pub env: Vec<(String, String)>,
}

impl Launch {
    pub fn new(program: impl Into<PathBuf>, args: &[&str]) -> Self {
        Self {
            program: program.into(),
            args: args.iter().map(|a| (*a).to_string()).collect(),
            ..Self::default()
        }
    }

    /// As a person would type it.
    pub fn text(&self) -> String {
        let name = self.program.file_name().unwrap_or_default().to_string_lossy();
        let mut out = name.into_owned();
        for a in &self.args {
            out.push(' ');
            if a.is_empty() || a.contains(char::is_whitespace) {
                out.push_str(&format!("\"{a}\""));
            } else {
                out.push_str(a);
            }
        }
        out
    }
}

/// A language server. It is started from the IDE's own folder or from the
/// PATH, never from the opened project.
#[derive(Clone)]
pub struct ServerSpec {
    pub id: &'static str,
    pub name: &'static str,
    pub languages: &'static [&'static str],
    pub launch: fn(&Env) -> Option<Launch>,
    pub options: fn(&Env, &Path) -> serde_json::Value,
    /// Answers `workspace/configuration` by section.
    pub settings: fn(section: &str) -> serde_json::Value,
    /// Sections of `settings` the server does not ask for but must be told, once it
    /// is ready (`workspace/didChangeConfiguration`); the JSON server is one.
    pub push: &'static [&'static str],
    /// What to do when it is not installed.
    pub missing: &'static str,
    /// Only for projects that use what it knows. Reads files only.
    pub wanted: fn(&Project) -> bool,
    /// Answers requests of the server that are not part of the protocol.
    pub answer: fn(method: &str, params: &serde_json::Value) -> Option<serde_json::Value>,
    /// Questions it has for another server.
    pub relay: Option<Relay>,
}

impl Default for ServerSpec {
    fn default() -> Self {
        Self {
            id: "",
            name: "",
            languages: &[],
            launch: |_| None,
            options: |_, _| serde_json::Value::Null,
            settings: |_| serde_json::Value::Null,
            push: &[],
            missing: "",
            wanted: |_| true,
            answer: |_, _| None,
            relay: None,
        }
    }
}

/// A server that asks another one: its notification `ask` with
/// `[[id, command, arguments]]` becomes `command` of `server`, and the answer
/// goes back as the notification `reply` with `[[id, body]]`.
#[derive(Clone, Copy)]
pub struct Relay {
    pub ask: &'static str,
    pub server: &'static str,
    pub command: &'static str,
    pub reply: &'static str,
}

/// Formats files instead of a language server.
#[derive(Clone, Copy)]
pub struct Formatter {
    pub name: &'static str,
    pub languages: &'static [&'static str],
    /// Does this project want it for such files? Reads files only. The second
    /// value says whether a language server could do it as well.
    pub wanted: fn(&Project, server: bool) -> bool,
    /// The new text. Runs off the UI thread.
    pub run: fn(&Env, &Project, &Path, &str) -> Result<String, String>,
}

/// Something that can be run, as saved in the project.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunConfig {
    pub name: String,
    /// The [`RunType`] it belongs to.
    pub kind: String,
    /// What to run; the run type says what it means (a file, a script name).
    pub target: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub args: String,
    /// Relative to the project; empty is the project folder.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub dir: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub env: Vec<(String, String)>,
    /// A file of `NAME=value` lines, relative to the project, read before each start;
    /// `env` wins over it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub env_file: String,
    /// The values of the fields its [`RunType`] adds ([`RunType::fields`]), by key.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub options: std::collections::BTreeMap<String, String>,
    /// May run more than once at the same time; otherwise starting it again stops the
    /// one that runs first.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub parallel: bool,
    /// Configurations, by name, that run first and have to succeed ("Before launch").
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub before: Vec<String>,
    /// Found in the project and not saved by anyone.
    #[serde(skip)]
    pub found: bool,
    /// Made to run one file or one test, and kept only until the IDE closes or the
    /// user saves it.
    #[serde(skip)]
    pub temporary: bool,
}

impl RunConfig {
    pub fn option(&self, key: &str) -> &str {
        self.options.get(key).map_or("", String::as_str)
    }

    /// Whether both start the same thing, whatever their names.
    pub fn same_as(&self, other: &RunConfig) -> bool {
        self.kind == other.kind && self.target == other.target && self.dir == other.dir
    }

    /// What is wrong with it before it is run, or saved, in the user's words.
    pub fn problem(&self, all: &[RunConfig]) -> Option<String> {
        let name = self.name.trim();
        if name.is_empty() {
            return Some("Give it a name.".into());
        }
        if all.iter().filter(|c| c.name.trim() == name).count() > 1 {
            return Some(format!("Another configuration is called \"{name}\"."));
        }
        if self.before.iter().any(|b| b == &self.name) {
            return Some("It cannot run itself before it starts.".into());
        }
        None
    }

    /// The variables of `env_file` and `env`, the latter winning.
    pub fn variables(&self, root: &Path) -> Result<Vec<(String, String)>, String> {
        let mut out = Vec::new();
        if !self.env_file.trim().is_empty() {
            let path = root.join(self.env_file.trim());
            let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", self.env_file.trim()))?;
            out = env_file(&text);
        }
        for (k, v) in &self.env {
            out.retain(|(o, _)| o != k);
            out.push((k.clone(), v.clone()));
        }
        Ok(out)
    }
}

/// The variables of a `.env` file: `NAME=value` lines, `export` allowed, `#` starts
/// a comment line, and quotes around a value are taken off.
pub fn env_file(text: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let line = line.strip_prefix("export ").unwrap_or(line).trim_start();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let k = k.trim();
        if k.is_empty() || k.contains(char::is_whitespace) {
            continue;
        }
        let v = v.trim();
        let v = if v.len() >= 2 && (v.starts_with('"') && v.ends_with('"') || v.starts_with('\'') && v.ends_with('\''))
        {
            let inner = &v[1..v.len() - 1];
            if v.starts_with('"') {
                inner.replace("\\n", "\n").replace("\\\"", "\"")
            } else {
                inner.to_string()
            }
        } else {
            // An unquoted value ends at " #".
            v.split(" #").next().unwrap_or_default().trim_end().to_string()
        };
        out.retain(|(o, _)| o != k);
        out.push((k.to_string(), v));
    }
    out
}

/// A field a kind of configuration adds to the dialog, its value kept in
/// [`RunConfig::options`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunField {
    pub key: &'static str,
    pub label: &'static str,
    /// Grey text in the empty field: what is used when it is left empty.
    pub hint: String,
    pub kind: FieldKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FieldKind {
    Text,
    /// One of these, or what the user types.
    Choice(Vec<String>),
    /// A file of the computer, with a button to pick it.
    File,
    /// On or off: "true" or empty.
    Check,
}

/// A kind of run configuration.
pub trait RunType: Send + Sync {
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;
    /// The name of an icon of the platform or of a plugin.
    fn icon(&self) -> &'static str;
    /// What `target` means, as the label of its field.
    fn target_label(&self) -> &'static str;
    /// What `target` can be in this project, offered in its field (the scripts of a
    /// manifest); the user may still type another.
    fn targets(&self, _project: &Project) -> Vec<String> {
        Vec::new()
    }
    /// Whether `target` is a file of the project, picked with a button.
    fn target_is_file(&self) -> bool {
        false
    }
    /// The fields it adds to the dialog, below the target.
    fn fields(&self, _project: &Project) -> Vec<RunField> {
        Vec::new()
    }
    /// Configurations that are plain to see in the project. Reads files only.
    fn detect(&self, _project: &Project) -> Vec<RunConfig> {
        Vec::new()
    }
    /// A configuration that runs this file.
    fn for_file(&self, _project: &Project, _file: &Path) -> Option<RunConfig> {
        None
    }
    fn launch(&self, config: &RunConfig, project: &Project, env: &Env) -> Result<Launch, String>;
    /// Can its programs be debugged at all?
    fn debugs(&self) -> bool {
        false
    }
    /// How to start the same under the debugger.
    fn debug(&self, _config: &RunConfig, _project: &Project, _env: &Env) -> Option<Result<DebugLaunch, String>> {
        None
    }
    /// Whether its runs are tests whose results it can read: they show in the Tests
    /// window, not in Run.
    fn tests(&self, _config: &RunConfig, _project: &Project) -> bool {
        false
    }
    /// The results of a run of `config` that has ended: `None` when it wrote none.
    fn report(&self, _config: &RunConfig, _project: &Project, _env: &Env) -> Option<Result<TestReport, String>> {
        None
    }
    /// The tests a file holds, for the run marks beside them.
    fn tests_in(&self, _project: &Project, _file: &Path, _text: &str) -> Vec<TestMark> {
        Vec::new()
    }
    /// A configuration that runs only these tests (or the groups they are in).
    fn only(&self, _config: &RunConfig, _project: &Project, _tests: &[TestPick]) -> Option<RunConfig> {
        None
    }
}

/// How a test ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Passed,
    Failed,
    Skipped,
}

/// One test of a run.
#[derive(Clone, Debug, PartialEq)]
pub struct TestCase {
    /// The file it is in.
    pub file: PathBuf,
    /// The groups it is in, the outer first.
    pub groups: Vec<String>,
    pub name: String,
    /// The tool's own set of runs it is in (a browser of Playwright), or "".
    pub project: String,
    /// Where it is written, from 0.
    pub line: Option<usize>,
    pub outcome: Outcome,
    pub millis: Option<f64>,
    /// Why it failed, as the tool said it.
    pub message: String,
    /// The line in the project where it failed, from 0.
    pub failed_at: Option<(PathBuf, usize)>,
}

/// What a run of tests found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TestReport {
    pub cases: Vec<TestCase>,
    /// Files that could not be run at all, and why (no file: the run itself).
    pub errors: Vec<(Option<PathBuf>, String)>,
}

/// A test or a group of tests written in a file, for the mark beside it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestMark {
    /// From 0.
    pub line: usize,
    /// The groups it is in, the outer first.
    pub groups: Vec<String>,
    pub name: String,
    pub group: bool,
    /// Its name is filled in at run time (`each`): it runs as the group it is in, and its
    /// results are told by its line.
    pub filled: bool,
}

/// A test (or a group) to run by itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestPick {
    pub file: PathBuf,
    pub groups: Vec<String>,
    pub name: String,
    /// From 0.
    pub line: Option<usize>,
    pub group: bool,
}

/// A program waiting for a debugger, and who talks to it.
pub struct DebugLaunch {
    pub launch: Launch,
    pub debugger: Arc<dyn Debugger>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Breakpoint {
    pub file: PathBuf,
    /// From 0.
    pub line: usize,
    pub condition: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Over,
    Into,
    Out,
}

#[derive(Clone, Debug)]
pub enum DebugCommand {
    Breakpoints(Vec<Breakpoint>),
    Resume,
    Pause,
    Step(Step),
    /// Children of a value, by its reference.
    Expand(String),
    Evaluate {
        frame: usize,
        text: String,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Value {
    pub name: String,
    pub text: String,
    pub kind: String,
    /// Set if it has children.
    pub reference: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Frame {
    pub name: String,
    pub file: Option<PathBuf>,
    pub line: usize,
    pub scopes: Vec<Value>,
}

#[derive(Clone, Debug)]
pub enum DebugEvent {
    Ready,
    Paused {
        reason: String,
        frames: Vec<Frame>,
    },
    Resumed,
    Children {
        reference: String,
        values: Vec<Value>,
    },
    Evaluated {
        text: String,
        result: Result<Value, String>,
    },
    Failed(String),
    Ended,
}

/// Talks to a debugged program on its own thread, until it ends.
pub trait Debugger: Send + Sync {
    /// `output` is every line the program prints, for those that say there
    /// where they listen.
    fn run(
        &self,
        breakpoints: Vec<Breakpoint>,
        output: std::sync::mpsc::Receiver<String>,
        commands: std::sync::mpsc::Receiver<DebugCommand>,
        events: Box<dyn Fn(DebugEvent) + Send>,
    );
}

/// A new project.
#[derive(Clone)]
pub struct Template {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub icon: &'static str,
    /// Paths and texts, made from what is known of the project.
    pub files: fn(&ProjectInfo) -> Vec<(String, String)>,
    /// Opened first.
    pub open: &'static str,
}

/// What New Project knows of the project it makes, for a template to write in.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProjectInfo {
    /// The folder's name: `my-shop`.
    pub name: String,
    /// The name as words: `My Shop`.
    pub title: String,
    /// One sentence, or empty.
    pub description: String,
    /// Who makes it, as Git knows them; may be empty.
    pub author: String,
    pub year: i32,
}

impl ProjectInfo {
    pub fn new(name: &str, description: &str, author: &str) -> Self {
        let title = name
            .split(['-', '_', '.', ' '])
            .filter(|w| !w.is_empty())
            .map(|w| {
                let mut c = w.chars();
                c.next()
                    .map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
            })
            .collect::<Vec<_>>()
            .join(" ");
        Self {
            name: name.to_string(),
            title,
            description: description.trim().to_string(),
            author: author.trim().to_string(),
            year: this_year(),
        }
    }
}

/// The year now, by the calendar (UTC).
pub fn this_year() -> i32 {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    year_of_day((secs / 86_400) as i64)
}

/// The year of a day counted from 1970-01-01, by Howard Hinnant's civil calendar.
fn year_of_day(days: i64) -> i32 {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2)) as i32
}

#[cfg(test)]
mod template_tests {
    use super::*;

    #[test]
    fn places_are_found_and_the_rest_is_kept() {
        let t = LiveTemplate {
            text: "for (let $I:i$ = 0; $I$ < $LIST$.length; $I$ += 1) {\n\t$END$\n} // ${x} $5 a || b".into(),
            ..LiveTemplate::default()
        };
        let (text, places, end) = t.expand();
        assert_eq!(text, "for (let i = 0; i < .length; i += 1) {\n\t\n} // ${x} $5 a || b");
        assert_eq!(places.len(), 2);
        assert_eq!(places[0], vec![9..10, 16..17, 29..30]);
        assert_eq!(places[1], vec![20..20]);
        assert_eq!(end, Some(text.find("\n\t").unwrap() + 2));
    }
}

#[cfg(test)]
mod info_tests {
    use super::*;

    #[test]
    fn the_title_and_the_year_come_from_the_name_and_the_day() {
        let i = ProjectInfo::new("my-shop_2", " A shop. ", "Ada");
        assert_eq!((i.title.as_str(), i.description.as_str()), ("My Shop 2", "A shop."));
        assert_eq!(year_of_day(0), 1970);
        assert_eq!(year_of_day(20_818), 2026, "2026-12-31");
        assert_eq!(year_of_day(20_819), 2027, "2027-01-01");
        assert_eq!(year_of_day(11_016), 2000, "2000-02-29");
    }
}

/// A program that makes a new project, such as `npm create vite`. It runs in the
/// Terminal, in the new and empty project folder, and asks its own questions.
pub struct Generator {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub icon: &'static str,
    /// Where to read about it.
    pub site: &'static str,
    /// The arguments for a package manager (its id) that make the project named
    /// `name` in the current folder; `None` if that manager cannot run it.
    pub command: fn(manager: &str, name: &str) -> Option<Vec<String>>,
    /// The project as the IDE writes it itself, with the framework already set up;
    /// `None` where only the generator makes one.
    pub starter: Option<Starter>,
    /// A file in the folder once the generator has made the project; Git starts then.
    pub made: &'static str,
}

/// A framework's project as the IDE writes it: the files, then the packages are
/// installed. The generator stays there for whoever wants its questions.
#[derive(Clone, Copy)]
pub struct Starter {
    /// What it writes, in a few words: "Express 5, a JSON route and a page".
    pub about: &'static str,
    /// What the framework's own generator makes instead, in a few words.
    pub generator: &'static str,
    /// Paths and texts, for this project and package manager.
    pub files: fn(&ProjectInfo, manager: &str) -> Vec<(String, String)>,
    /// Opened first.
    pub open: &'static str,
}

/// Short text that Tab makes into code: `log` becomes `console.log($END$);`. In the
/// text, `$NAME$` is a place to fill in (the same name is filled in everywhere at
/// once), `$NAME:text$` one that shows `text` until it is filled in, and `$END$` is
/// where the caret goes last.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LiveTemplate {
    /// What it is listed under: "JavaScript", "React", "My templates".
    pub group: String,
    pub abbr: String,
    pub description: String,
    pub text: String,
    /// The languages (ids) it works in; empty is all of them.
    pub languages: Vec<String>,
}

impl LiveTemplate {
    /// The key it is turned off by.
    pub fn key(&self) -> String {
        format!("{}/{}", self.group, self.abbr)
    }

    pub fn works_in(&self, language: Option<&str>) -> bool {
        self.languages.is_empty() || language.is_some_and(|l| self.languages.iter().any(|x| x == l))
    }

    /// The text with its places taken out: the text, the places by name in the order
    /// they come first (each with every range it stands at, in letters), and where
    /// `$END$` was.
    pub fn expand(&self) -> (String, Vec<Vec<std::ops::Range<usize>>>, Option<usize>) {
        let mut out = String::new();
        let mut names: Vec<String> = Vec::new();
        let mut places: Vec<Vec<std::ops::Range<usize>>> = Vec::new();
        let mut end = None;
        let mut letters = 0;
        let mut rest = self.text.as_str();
        while let Some(i) = rest.find('$') {
            let (head, tail) = rest.split_at(i);
            out.push_str(head);
            letters += head.chars().count();
            let after = &tail[1..];
            // A place is $WORD$ or $WORD:text$; "${x}" and a lone "$" stay as they are.
            let place = after.find('$').filter(|&n| {
                let (word, _) = after[..n].split_once(':').unwrap_or((&after[..n], ""));
                !word.is_empty() && word.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            });
            let Some(n) = place else {
                out.push('$');
                letters += 1;
                rest = after;
                continue;
            };
            let (name, shown) = after[..n].split_once(':').unwrap_or((&after[..n], ""));
            rest = &after[n + 1..];
            if name == "END" {
                end = Some(letters);
                continue;
            }
            // Filled in once: every other place of the name shows the same.
            let shown = match names.iter().position(|x| x == name) {
                Some(k) => {
                    let r = &places[k][0];
                    out.chars().skip(r.start).take(r.len()).collect::<String>()
                }
                None => shown.to_string(),
            };
            let at = letters..letters + shown.chars().count();
            match names.iter().position(|x| x == name) {
                Some(k) => places[k].push(at),
                None => {
                    names.push(name.to_string());
                    places.push(vec![at]);
                }
            }
            letters += shown.chars().count();
            out.push_str(&shown);
        }
        out.push_str(rest);
        (out, places, end)
    }
}

/// A choice a generator offers in New Project, made into its command-line flags.
#[derive(Clone, Copy, Debug)]
pub struct GeneratorOption {
    pub id: &'static str,
    pub label: &'static str,
    /// The values to choose from, (value, shown); empty for a check box, whose
    /// values are "true" and "false".
    pub values: &'static [(&'static str, &'static str)],
    pub default: &'static str,
}

/// The arguments of a generator for a package manager, a project name and the
/// choices made by option id (with "version", and "git": whether New Project makes
/// a Git repository); `None` when that manager cannot run it.
pub type GeneratorCommand =
    fn(manager: &str, name: &str, chosen: &std::collections::BTreeMap<String, String>) -> Option<Vec<String>>;

/// What New Project knows of a generator besides its command: its section of the
/// list, its choices and versions. Kept apart from [`Generator`], so editions that
/// have none need not say so.
pub struct GeneratorMore {
    /// The [`Generator`] it is about.
    pub id: &'static str,
    /// Its section of the list: "Frameworks", "Back end", "Apps", "Libraries".
    pub section: &'static str,
    pub options: Vec<GeneratorOption>,
    /// The versions that may be chosen besides the newest ("latest" first).
    pub versions: &'static [&'static str],
    /// The arguments for a package manager, with the choices by option id (and
    /// "version"); `None` if that manager cannot run it.
    pub command: GeneratorCommand,
    /// The files and folders it makes, roughly, for the picture of the new folder.
    pub makes: &'static [&'static str],
    /// Variables it is run with, such as one that stops it asking a question no
    /// flag answers.
    pub vars: &'static [(&'static str, &'static str)],
}

/// The versions of a runtime on this computer, for New Project to choose from: each
/// one a name to show and the folder of its programs.
pub struct Runtimes {
    /// What they are, for the label: "Node.js".
    pub name: &'static str,
    pub find: fn(&crate::env::Env) -> Vec<(String, PathBuf)>,
}

/// A program that installs packages and runs generators: npm, pnpm, yarn…
#[derive(Clone, Copy)]
pub struct PackageManager {
    /// Also the program's name.
    pub id: &'static str,
    pub name: &'static str,
    /// How to get it, when it is not installed.
    pub get: &'static str,
}

/// Everything the plugins added.
#[derive(Default)]
pub struct Registry {
    pub languages: Vec<Arc<Language>>,
    pub file_types: Vec<FileType>,
    pub servers: Vec<ServerSpec>,
    pub formatters: Vec<Formatter>,
    pub run_types: Vec<Arc<dyn RunType>>,
    pub templates: Vec<Template>,
    pub generators: Vec<Generator>,
    /// More about generators, by their id: options, versions, sections of the list.
    pub generator_more: Vec<GeneratorMore>,
    pub package_managers: Vec<PackageManager>,
    /// The runtimes a new project can be made with.
    pub runtimes: Vec<Runtimes>,
    /// The plugins' live templates.
    pub live_templates: Vec<LiveTemplate>,
    /// The user's own file types (Settings › File Types): a name or `*` pattern and the
    /// language id it opens as. They come before the plugins'.
    pub user_types: std::sync::RwLock<Vec<(String, String)>>,
    /// Folders that are built or downloaded, never written by hand.
    pub generated_dirs: Vec<&'static str>,
    /// Folders inside what was installed with the IDE whose programs come after the
    /// user's PATH, such as a runtime the IDE brings for computers without one.
    pub bundled_path: Vec<&'static str>,
    /// Themes a plugin brings: an id and the text of a theme file (see [`crate::themes`]).
    pub themes: Vec<(&'static str, &'static str)>,
    pub icon_packs: Vec<IconPack>,
}

/// Icons that take the place of the built-in ones with the same names.
#[derive(Clone, Debug)]
pub struct IconPack {
    pub id: &'static str,
    pub name: &'static str,
    /// SVGs by name; `<name>_dark` is the one for dark themes.
    pub icons: &'static [(&'static str, &'static [u8])],
}

impl Registry {
    pub fn language(&self, id: &str) -> Option<&Arc<Language>> {
        self.languages.iter().find(|l| l.id == id)
    }

    /// The language of a file, by its whole name first.
    pub fn language_of(&self, path: &Path) -> Option<&Arc<Language>> {
        let name = path.file_name()?.to_str()?;
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default();
        if let Some(l) = self.user_language(name) {
            return Some(l);
        }
        let named = self.languages.iter().find(|l| l.file_names.contains(&name));
        named.or_else(|| {
            self.languages
                .iter()
                .find(|l| l.extensions.iter().any(|e| e.eq_ignore_ascii_case(ext)))
        })
    }

    /// The language the user said a file name opens as.
    fn user_language(&self, name: &str) -> Option<&Arc<Language>> {
        let types = self.user_types.read().ok()?;
        let id = types
            .iter()
            .find(|(p, _)| p == name || (p.contains('*') && fits(p, name)))?
            .1
            .clone();
        drop(types);
        self.languages.iter().find(|l| l.id == id)
    }

    pub fn icon_of(&self, path: &Path) -> Option<FileIcon> {
        let name = path.file_name()?.to_str()?;
        if let Some(i) = self.user_language(name).and_then(|l| l.icon) {
            return Some(i);
        }
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default();
        let by_name = self.file_types.iter().find(|t| t.file_names.contains(&name));
        let by_pattern = || {
            self.file_types
                .iter()
                .find(|t| t.patterns.iter().any(|p| fits(p, name)))
        };
        let by_ext = || {
            self.file_types
                .iter()
                .find(|t| t.extensions.iter().any(|e| e.eq_ignore_ascii_case(ext)))
        };
        by_name
            .or_else(by_pattern)
            .or_else(by_ext)
            .map(|t| t.icon)
            .or_else(|| self.language_of(path).and_then(|l| l.icon))
    }

    pub fn run_type(&self, id: &str) -> Option<&Arc<dyn RunType>> {
        self.run_types.iter().find(|r| r.id() == id)
    }

    pub fn servers_for<'a>(&'a self, language: &'a str) -> impl Iterator<Item = &'a ServerSpec> {
        self.servers.iter().filter(move |s| s.languages.contains(&language))
    }

    pub fn is_generated(&self, dir_name: &str) -> bool {
        self.generated_dirs.contains(&dir_name)
    }
}

#[cfg(test)]
mod tests {
    use super::fits;

    #[test]
    fn names_fit_patterns() {
        assert!(fits("*.test.ts", "cart.test.ts"));
        assert!(!fits("*.test.ts", ".test.ts"));
        assert!(fits(".env.*", ".env.staging"));
        assert!(!fits(".env.*", ".env."));
        assert!(fits("*lock*", "pnpm-lock.yaml"));
        assert!(fits("LICENSE", "LICENSE"));
        assert!(!fits("LICENSE", "LICENSES"));
    }
}

#[cfg(test)]
mod run_tests {
    use super::*;

    #[test]
    fn env_files_read_as_dotenv_does() {
        let text = "# a comment\nexport PORT=3000\nNAME=\"a b\"\nRAW='x\\ny'\nTAIL=v # note\nBAD LINE\n=x\nPORT=4000\n";
        assert_eq!(
            env_file(text),
            vec![
                ("NAME".to_string(), "a b".to_string()),
                ("RAW".to_string(), "x\\ny".to_string()),
                ("TAIL".to_string(), "v".to_string()),
                ("PORT".to_string(), "4000".to_string()),
            ]
        );
    }

    #[test]
    fn a_configuration_needs_its_own_name() {
        let a = RunConfig {
            name: "dev".into(),
            ..RunConfig::default()
        };
        let b = RunConfig {
            name: "dev ".into(),
            ..RunConfig::default()
        };
        let empty = RunConfig::default();
        assert!(a.problem(std::slice::from_ref(&a)).is_none());
        assert!(a.problem(&[a.clone(), b.clone()]).is_some());
        assert!(empty.problem(&[]).is_some());
        let own = RunConfig {
            before: vec!["dev".into()],
            ..a.clone()
        };
        assert!(own.problem(std::slice::from_ref(&own)).is_some());
    }

    #[test]
    fn the_variables_of_the_list_win_over_the_file() {
        let d = std::env::temp_dir().join(format!("daedalus-env-{}", std::process::id()));
        std::fs::create_dir_all(&d).expect("dir");
        std::fs::write(d.join(".env"), "A=1\nB=2\n").expect("w");
        let c = RunConfig {
            env_file: ".env".into(),
            env: vec![("B".into(), "3".into())],
            ..RunConfig::default()
        };
        assert_eq!(
            c.variables(&d).expect("read"),
            vec![("A".to_string(), "1".to_string()), ("B".to_string(), "3".to_string())]
        );
        let missing = RunConfig {
            env_file: "nope.env".into(),
            ..RunConfig::default()
        };
        assert!(missing.variables(&d).is_err());
        std::fs::remove_dir_all(d).ok();
    }
}
