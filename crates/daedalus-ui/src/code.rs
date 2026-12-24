//! Between the editors and the language servers: who is started, what they
//! are asked, and what happens with the answers.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use daedalus_platform::ext::Formatter;
use daedalus_platform::lsp::{self, Client, Incoming, Pos, Severity};
use daedalus_platform::text::search::fuzzy;
use daedalus_platform::text::{Caret, Carets, Edit, EditKind, ops};
use serde_json::{Value, json};

use crate::editor::{Completing, Editor};
use crate::ide::{Content, Found, Ide, Tone};

#[derive(Clone)]
enum Ask {
    Completion {
        path: PathBuf,
        start: usize,
        round: u64,
    },
    CompletionDocs {
        path: PathBuf,
        label: String,
    },
    CompletionExtra {
        path: PathBuf,
    },
    Hover {
        path: PathBuf,
        pos: usize,
    },
    Signature {
        path: PathBuf,
    },
    Definition,
    LiveSymbols {
        query: String,
    },
    References {
        name: String,
    },
    Rename,
    Format {
        path: PathBuf,
        save: bool,
        version: u64,
    },
    Fixes {
        path: PathBuf,
    },
    ResolveFix,
    Hints {
        path: PathBuf,
        version: u64,
        line: usize,
    },
    Problems {
        path: PathBuf,
    },
    Colors {
        path: PathBuf,
        version: u64,
    },
    Linked {
        path: PathBuf,
        version: u64,
        head: usize,
    },
    Symbols {
        name: String,
    },
    Imports,
    /// For the server that asked, under its own number.
    Relayed {
        from: &'static str,
        reply: &'static str,
        number: Value,
    },
}

/// A question, and who else could answer it if this server cannot.
struct Asked {
    why: Ask,
    method: String,
    params: Value,
    rest: Vec<&'static str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServerState {
    Starting,
    Ready,
    Stopped(String),
    Missing,
}

pub struct Server {
    pub id: &'static str,
    pub name: &'static str,
    pub state: ServerState,
    client: Option<Client>,
    can: Value,
    asked: HashMap<u64, Asked>,
    /// The version of each open file the server knows.
    open: HashMap<PathBuf, u64>,
    restarts: usize,
    /// Answers of an older run of this server are not for us.
    run: usize,
}

#[derive(Default)]
pub struct Code {
    pub servers: Vec<Server>,
    runs: usize,
    told: HashSet<&'static str>,
    /// The PATH of the user's shell was read: what is not found is missing.
    path_known: bool,
    /// Which servers this project wants, looked up once.
    wanted: HashMap<&'static str, bool>,
    round: u64,
}

impl Code {
    /// Forgets that servers were missing, so they are looked for again.
    pub fn retry_missing(&mut self) {
        self.path_known = true;
        self.servers.retain(|s| s.state != ServerState::Missing);
    }

    pub fn restart(&mut self) {
        self.servers.clear();
        self.wanted.clear();
    }

    /// The project's files changed, so it may want other servers now.
    pub fn look_again(&mut self) {
        self.wanted.clear();
    }

    pub fn closed(&mut self, path: &Path) {
        for s in &mut self.servers {
            if s.open.remove(path).is_some()
                && let Some(c) = &s.client
            {
                c.close(path);
            }
        }
    }

    pub fn saved(&self, path: &Path) {
        for s in self.servers.iter().filter(|s| s.open.contains_key(path)) {
            if let Some(c) = &s.client {
                c.save(path);
            }
        }
    }

    fn all(&self, path: &Path, can: &str) -> Vec<usize> {
        let able = |s: &Server| {
            let v = &s.can[can];
            s.state == ServerState::Ready && s.open.contains_key(path) && (v.is_object() || v == true)
        };
        (0..self.servers.len()).filter(|i| able(&self.servers[*i])).collect()
    }

    fn who(&self, path: &Path, can: &str) -> Option<usize> {
        self.all(path, can).first().copied()
    }

    pub fn can(&self, path: Option<&Path>, what: &str) -> bool {
        path.is_some_and(|p| self.who(p, what).is_some())
    }

    fn ask(&mut self, path: &Path, can: &str, method: &str, params: Value, why: Ask) -> bool {
        let all = self.all(path, can);
        let Some(i) = all.first() else { return false };
        let rest = all[1..].iter().map(|i| self.servers[*i].id).collect();
        self.ask_then(*i, method, params, why, rest)
    }

    fn ask_server(&mut self, i: usize, method: &str, params: Value, why: Ask) -> bool {
        self.ask_then(i, method, params, why, Vec::new())
    }

    fn ask_then(&mut self, i: usize, method: &str, params: Value, why: Ask, rest: Vec<&'static str>) -> bool {
        let s = &mut self.servers[i];
        let Some(c) = &mut s.client else { return false };
        let id = c.request(method, params.clone());
        s.asked.insert(
            id,
            Asked {
                why,
                method: method.into(),
                params,
                rest,
            },
        );
        true
    }

    /// The server's line for the status bar.
    pub fn status(&self, path: &Path) -> Option<&Server> {
        self.servers
            .iter()
            .find(|s| s.open.contains_key(path) && s.state == ServerState::Ready)
            .or_else(|| self.servers.iter().find(|s| s.open.contains_key(path)))
    }
}

/// Starts servers, sends changed files, and asks again what depends on them.
pub fn tick(ide: &mut Ide) {
    let Some(root) = ide.project.as_ref().map(|p| p.root.clone()) else {
        return;
    };
    if !ide.trusted {
        return;
    }
    let registry = ide.registry.clone();
    let mut wanted: Vec<(&'static str, PathBuf, &'static str)> = Vec::new();
    for t in &ide.tabs {
        if let Content::Editor(e) = &t.content
            && let Some(l) = &e.language
        {
            for s in registry.servers_for(l.id) {
                let project = ide.project.as_ref();
                let on = *ide
                    .code
                    .wanted
                    .entry(s.id)
                    .or_insert_with(|| project.is_some_and(|p| (s.wanted)(p)));
                if on {
                    wanted.push((s.id, e.path.clone(), l.id));
                }
            }
        }
    }
    for (server, path, language) in wanted {
        let i = match ide.code.servers.iter().position(|s| s.id == server) {
            Some(i) => i,
            None => start(ide, server, &root, 0),
        };
        let Some(e) = ide.editor_of(&path) else { continue };
        let (version, rests) = (
            e.buffer.version() + 1,
            e.changed_at.elapsed() > Duration::from_millis(220),
        );
        let known = ide.code.servers[i].open.get(&path).copied();
        if known == Some(version) {
            continue;
        }
        if known.is_some() && !rests {
            ide.ctx.request_repaint_after(Duration::from_millis(230));
            continue;
        }
        sync(ide, i, &path, language);
    }
    hints(ide);
    colors(ide);
    linked(ide);
}

fn sync(ide: &mut Ide, i: usize, path: &Path, language: &str) {
    let Some(e) = ide.editor_of(path) else { return };
    let (version, text) = (e.buffer.version() + 1, e.buffer.rope().to_string());
    let s = &mut ide.code.servers[i];
    let Some(c) = &s.client else {
        s.open.insert(path.to_path_buf(), version);
        return;
    };
    match s.open.insert(path.to_path_buf(), version) {
        None => c.open(path, language, version, &text),
        Some(v) if v != version => c.change(path, version, &text),
        Some(_) => return,
    }
    ask_problems(ide, i, path);
}

/// Some servers tell the problems of a file only when they are asked.
fn ask_problems(ide: &mut Ide, i: usize, path: &Path) {
    let s = &ide.code.servers[i];
    if s.state != ServerState::Ready || !s.can["diagnosticProvider"].is_object() {
        return;
    }
    let params = json!({"textDocument": {"uri": lsp::to_uri(path)}});
    let why = Ask::Problems { path: path.into() };
    ide.code.ask_server(i, "textDocument/diagnostic", params, why);
}

fn ask_all_problems(ide: &mut Ide, i: usize) {
    let open: Vec<PathBuf> = ide.code.servers[i].open.keys().cloned().collect();
    for path in open {
        ask_problems(ide, i, &path);
    }
}

/// Every server of the file gets its newest text before it is asked.
fn sync_now(ide: &mut Ide, path: &Path) {
    let language = ide.editor_of(path).and_then(|e| e.language.as_ref().map(|l| l.id));
    let Some(language) = language else { return };
    for i in 0..ide.code.servers.len() {
        if ide.code.servers[i].open.contains_key(path) {
            sync(ide, i, path, language);
        }
    }
}

fn start(ide: &mut Ide, id: &'static str, root: &Path, restarts: usize) -> usize {
    let registry = ide.registry.clone();
    let i = ide.code.servers.len();
    ide.code.runs += 1;
    let run = ide.code.runs;
    let Some(spec) = registry.servers.iter().find(|s| s.id == id) else {
        return i.saturating_sub(1);
    };
    let post = ide.jobs.post();
    let made = Client::start(spec, &ide.env, root, move |m| {
        post.send(move |ide: &mut Ide| {
            if let Some(i) = ide.code.servers.iter().position(|s| s.id == id && s.run == run) {
                receive(ide, i, m);
            }
        });
    });
    let (client, state) = match made {
        Ok(c) => (Some(c), ServerState::Starting),
        Err(why) => {
            if ide.code.path_known && ide.code.told.insert(id) {
                let title = format!("{} is not running", spec.name);
                ide.note(Tone::Warning, &title, &why);
            }
            (None, ServerState::Missing)
        }
    };
    ide.code.servers.push(Server {
        id,
        name: spec.name,
        state,
        client,
        can: Value::Null,
        asked: HashMap::new(),
        open: HashMap::new(),
        restarts,
        run,
    });
    i
}

fn receive(ide: &mut Ide, i: usize, m: Incoming) {
    match m {
        Incoming::Ready(can) => {
            ide.code.servers[i].can = can;
            ide.code.servers[i].state = ServerState::Ready;
            ask_all_problems(ide, i);
        }
        Incoming::Notification { method, params } => {
            let id = ide.code.servers[i].id;
            let relay = ide.registry.servers.iter().find(|s| s.id == id).and_then(|s| s.relay);
            if let Some(r) = relay.filter(|r| r.ask == method) {
                relayed(ide, i, r, &params);
            } else if method == "workspace/diagnostic/refresh" {
                ask_all_problems(ide, i);
            } else if method == "textDocument/publishDiagnostics" {
                let path = params["uri"].as_str().and_then(lsp::from_uri);
                if let Some(e) = path.and_then(|p| ide.editor_of(&p)) {
                    e.problems.insert(id, lsp::diagnostics(&params));
                    // The server knows more now, for example new packages.
                    e.hints_for = None;
                }
            }
        }
        Incoming::ApplyEdit(edit) => ide.apply_edits(lsp::workspace_edit(&edit)),
        Incoming::Response { id, result } => {
            if let Some(why) = ide.code.servers[i].asked.remove(&id) {
                answered(ide, i, why, result);
            }
        }
        Incoming::Exited(why) => {
            let s = ide.code.servers.remove(i);
            for t in &mut ide.tabs {
                if let Content::Editor(e) = &mut t.content {
                    e.problems.remove(s.id);
                }
            }
            let root = ide.project.as_ref().map(|p| p.root.clone());
            if let (true, Some(root)) = (s.restarts < 3, root) {
                start(ide, s.id, &root, s.restarts + 1);
                return;
            }
            ide.code.servers.push(Server {
                state: ServerState::Stopped(why.clone()),
                client: None,
                can: Value::Null,
                asked: HashMap::new(),
                ..s
            });
            let again = std::rc::Rc::new(|ide: &mut Ide| ide.code.restart());
            ide.note_with(
                Tone::Error,
                "Code help stopped",
                &why,
                vec![("Start again".into(), again)],
            );
        }
    }
}

fn relayed(ide: &mut Ide, i: usize, r: daedalus_platform::ext::Relay, params: &Value) {
    let from = ide.code.servers[i].id;
    let to = ide.code.servers.iter().position(|s| s.id == r.server);
    // One question, or a list of them.
    let one = if params[0].is_array() { &params[0] } else { params };
    let number = one[0].clone();
    let command = json!({"command": r.command, "arguments": [one[1], one[2]]});
    let why = Ask::Relayed {
        from,
        reply: r.reply,
        number: number.clone(),
    };
    let asked = to.is_some_and(|t| ide.code.ask_server(t, "workspace/executeCommand", command, why));
    if !asked && let Some(c) = &ide.code.servers[i].client {
        c.notify(r.reply, json!([[number, null]]));
    }
}

/// The next server is asked if this one has nothing to say.
fn answered(ide: &mut Ide, i: usize, a: Asked, result: Result<Value, String>) {
    let nothing = match &result {
        Err(_) | Ok(Value::Null) => true,
        Ok(Value::Array(l)) => l.is_empty(),
        Ok(v) => matches!(a.why, Ask::Rename) && lsp::workspace_edit(v).is_empty(),
    };
    if nothing {
        let mut rest = a.rest.into_iter();
        while let Some(id) = rest.next() {
            if let Some(n) = ide.code.servers.iter().position(|s| s.id == id) {
                let left = rest.collect();
                ide.code.ask_then(n, &a.method, a.params, a.why, left);
                return;
            }
        }
    }
    answer(ide, i, a.why, result);
}

fn answer(ide: &mut Ide, i: usize, why: Ask, result: Result<Value, String>) {
    let v = match result {
        Ok(v) => v,
        Err(e) => {
            // Only what the user asked for by name is worth a message.
            if let Ask::Rename | Ask::Format { .. } = why {
                ide.note(Tone::Warning, "The language server refused", &e);
            }
            if let Ask::References { .. } | Ask::Symbols { .. } = why {
                ide.found.busy = false;
            }
            if let Ask::Relayed { from, reply, number } = &why {
                tell(ide, from, reply, json!([[number, null]]));
            }
            if let Ask::Format { path, save: true, .. } = why {
                save_path(ide, &path);
            }
            return;
        }
    };
    let syntaxes = ide.syntaxes.clone();
    match why {
        Ask::Completion { path, start, round } => {
            let (mut items, incomplete) = lsp::completions(&v);
            let id = ide.code.servers[i].id;
            items.iter_mut().for_each(|c| c.server = id);
            if ide.code.round != round {
                return;
            }
            let Some(e) = ide.editor_of(&path) else { return };
            let head = e.carets.primary().head;
            if head < start || ops::word_at(&e.buffer, head).start != start {
                return;
            }
            // Several servers may answer; words are only for when none does.
            let mut c = e.completing.take().filter(|c| c.round == round).unwrap_or_default();
            if c.guessed && !items.is_empty() {
                c.items.clear();
                c.guessed = false;
            }
            (c.start, c.round) = (start, round);
            c.incomplete |= incomplete;
            c.items.extend(items);
            if c.items.is_empty() {
                c.items = words(e, start);
                c.guessed = true;
            }
            rank(e, &mut c);
            e.completing = (!c.shown.is_empty()).then_some(c);
        }
        Ask::CompletionDocs { path, label } => {
            if let Some(c) = ide.editor_of(&path).and_then(|e| e.completing.as_mut()) {
                let detail = v["detail"].as_str().unwrap_or_default();
                let docs = lsp::markup(&v["documentation"]);
                c.docs = Some((
                    label,
                    [detail, &docs]
                        .iter()
                        .filter(|s| !s.is_empty())
                        .copied()
                        .collect::<Vec<_>>()
                        .join("\n\n"),
                ));
            }
        }
        Ask::CompletionExtra { path } => {
            // An import, for example.
            let extra = lsp::text_edits(&v["additionalTextEdits"]);
            if let Some(e) = ide.editor_of(&path).filter(|_| !extra.is_empty()) {
                let edits = lsp::to_edits(&e.buffer, &extra);
                e.edit(&syntaxes, |b, c, _| {
                    b.apply(edits, c, EditKind::Other);
                });
            }
        }
        Ask::Hover { path, pos } => {
            let text = lsp::markup(&v["contents"]);
            if text.is_empty() {
                return;
            }
            // The view that asked may be the one put away, of a file in both panes.
            let mut hover = ide.editor_of(&path).map(|e| &mut e.hover).filter(|h| h.pos == pos);
            if hover.is_none() {
                hover = ide.tabs.iter_mut().find_map(|t| match &mut t.content {
                    crate::ide::Content::Mirror(m) if t.path.as_deref() == Some(path.as_path()) => {
                        Some(m.view.hover_mut()).filter(|h| h.pos == pos)
                    }
                    _ => None,
                });
            }
            if let Some(h) = hover {
                if !h.text.is_empty() {
                    h.text.push_str("\n\n");
                }
                h.text.push_str(&text);
            }
        }
        Ask::Signature { path } => {
            if let Some(e) = ide.editor_of(&path) {
                e.signature = lsp::signature(&v);
            }
        }
        Ask::Definition => match lsp::locations(&v).as_slice() {
            [] => ide.note(Tone::Info, "No declaration found", ""),
            [one] => ide.open_location(&one.clone()),
            many => {
                let many = many.to_vec();
                show_places(ide, "Declarations".into(), &many);
            }
        },
        Ask::References { name } => {
            let found = lsp::locations(&v);
            show_places(ide, format!("Usages of {name}"), &found);
        }
        Ask::Rename => {
            let edits = lsp::workspace_edit(&v);
            let (files, places) = (edits.len(), edits.iter().map(|e| e.1.len()).sum::<usize>());
            ide.apply_edits(edits);
            let s = |n: usize| if n == 1 { "" } else { "s" };
            ide.note(
                Tone::Good,
                &format!("Renamed in {places} place{} in {files} file{}", s(places), s(files)),
                "",
            );
        }
        Ask::Format { path, save, version } => {
            if let Some(e) = ide.editor_of(&path).filter(|e| e.buffer.version() == version) {
                e.apply(&lsp::text_edits(&v), &syntaxes);
            }
            if save {
                save_path(ide, &path);
            }
        }
        Ask::Fixes { path } => {
            let server = ide.code.servers[i].id;
            let list = v.as_array().cloned().unwrap_or_default();
            if let Some(e) = ide.editor_of(&path) {
                let fixes = e.fixes.get_or_insert_default();
                for mut f in list {
                    if f["disabled"].is_object() {
                        continue;
                    }
                    f["daedalusServer"] = json!(server);
                    fixes.push((f["title"].as_str().unwrap_or_default().to_string(), f));
                }
            }
        }
        Ask::ResolveFix => run_fix(ide, i, &v),
        Ask::Hints { path, version, line } => {
            let mask = hint_mask(&ide.settings);
            if let Some(e) = ide.editor_of(&path)
                && e.buffer.version() == version
                && e.hints_for == Some((version, line))
            {
                let lines = hint_lines(line, e.buffer.len_lines());
                let same = e.hints_of == version;
                let wanted = lsp::inlay_hints(&v)
                    .into_iter()
                    .filter(|h| mask & (1 << h.kind) != 0)
                    .collect();
                merge_hints(&mut e.hints, same, lines, wanted);
                e.hints_of = version;
            }
        }
        Ask::Problems { path } => {
            let id = ide.code.servers[i].id;
            if v["kind"] != "unchanged"
                && let Some(e) = ide.editor_of(&path)
            {
                e.problems.insert(id, lsp::diagnostics(&v));
            }
        }
        Ask::Linked { path, version, head } => {
            if let Some(e) = ide.editor_of(&path).filter(|e| e.buffer.version() == version) {
                let mut places: Vec<std::ops::Range<usize>> = v["ranges"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|r| {
                        let r = lsp::read_range(r);
                        r.start.at(&e.buffer)..r.end.at(&e.buffer)
                    })
                    .collect();
                places.sort_by_key(|r| r.start);
                if places.len() > 1 && places.iter().any(|r| r.start <= head && head <= r.end) {
                    e.linked = Some((version, places));
                }
            }
        }
        Ask::Colors { path, version } => {
            if let Some(e) = ide.editor_of(&path).filter(|e| e.buffer.version() == version) {
                e.colors = lsp::colors(&v);
            }
        }
        Ask::LiveSymbols { query } => {
            if ide.live_symbols.0 == query {
                ide.live_symbols.1.extend(lsp::symbols(&v));
                ide.live_symbols.2 += 1;
                ide.ctx.request_repaint();
            }
        }
        Ask::Symbols { name } => {
            let found = lsp::symbols(&v);
            let places: Vec<lsp::Location> = found.into_iter().map(|f| f.1).collect();
            show_places(ide, format!("Symbols like {name}"), &places);
        }
        Ask::Imports => {
            for f in v.as_array().into_iter().flatten() {
                run_fix(ide, i, f);
            }
        }
        Ask::Relayed { from, reply, number } => {
            let body = if v["body"].is_null() { &v } else { &v["body"] };
            tell(ide, from, reply, json!([[number, body]]));
        }
    }
}

fn tell(ide: &Ide, server: &str, method: &str, params: Value) {
    let s = ide.code.servers.iter().find(|s| s.id == server);
    if let Some(c) = s.and_then(|s| s.client.as_ref()) {
        c.notify(method, params);
    }
}

fn save_path(ide: &mut Ide, path: &Path) {
    if let Some(i) = ide.tabs.iter().position(|t| t.path.as_deref() == Some(path)) {
        ide.save_now(i);
    }
}

fn show_places(ide: &mut Ide, title: String, places: &[lsp::Location]) {
    let mut hits = Vec::new();
    let mut texts: HashMap<PathBuf, daedalus_platform::text::Buffer> = HashMap::new();
    for l in places {
        if !texts.contains_key(&l.path) {
            let text = match ide.editor_of(&l.path) {
                Some(e) => e.buffer.rope().to_string(),
                None => daedalus_platform::project::read_text(&l.path).unwrap_or_default(),
            };
            texts.insert(l.path.clone(), daedalus_platform::text::Buffer::new(&text));
        }
        let Some(b) = texts.get(&l.path) else { continue };
        let (line, start) = b.line_col(l.range.start.at(b));
        let end = b.line_col(l.range.end.at(b)).1;
        hits.push(daedalus_platform::search::Hit {
            path: l.path.clone(),
            line,
            start,
            end: end.max(start),
            text: b.line_text(line),
        });
    }
    hits.sort_by(|a, b| (&a.path, a.line, a.start).cmp(&(&b.path, b.line, b.start)));
    ide.found = Found {
        title,
        hits,
        busy: false,
    };
    ide.show_window("find");
}

// ---- completion -------------------------------------------------------------

/// Words of the file and the language, when no server knows better.
fn words(e: &Editor, start: usize) -> Vec<lsp::Completion> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut add = |w: &str, kind: &'static str| {
        if w.chars().count() > 2 && !w.starts_with(|c: char| c.is_ascii_digit()) && seen.insert(w.to_string()) {
            out.push(lsp::Completion {
                label: w.into(),
                insert: w.into(),
                filter: w.into(),
                sort: w.into(),
                kind,
                ..lsp::Completion::default()
            });
        }
    };
    if let Some(l) = e.language_at(start) {
        l.keywords.iter().for_each(|k| add(k, "keyword"));
    }
    let own = ops::word_at(&e.buffer, start);
    let own = e.buffer.slice(own);
    let text = e.buffer.rope().to_string();
    for w in text
        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
        .filter(|w| *w != own)
        .take(200_000)
    {
        add(w, "text");
    }
    out
}

/// Keeps the items that fit the typed word, the best first.
pub fn rank(e: &Editor, c: &mut Completing) {
    let head = e.carets.primary().head;
    let typed = e.buffer.slice(c.start..head.max(c.start));
    let mut scored: Vec<(i32, usize)> = c
        .items
        .iter()
        .enumerate()
        .filter_map(|(i, it)| {
            // Some servers filter on the text from an earlier start (".name").
            let name = it.filter.trim_start_matches(['.', '<', '"', '\'', '/', '@', ':']);
            // A server may know a longer word, such as "mt-4", than the
            // editor does.
            let from = it.edit.as_ref().map_or(c.start, |d| d.range.start.at(&e.buffer));
            let longer = (from < c.start).then(|| e.buffer.slice(from..head.max(from)));
            let typed = longer.as_ref().filter(|l| fuzzy(l, name).is_some()).unwrap_or(&typed);
            let mut s = fuzzy(typed, name)?.0;
            if longer.is_some() && !std::ptr::eq(typed, longer.as_ref().unwrap_or(typed)) {
                // Only its end fits: not what is being typed.
                s -= 60;
            }
            if name.starts_with(typed) {
                s += 40;
            }
            Some((if it.deprecated { s - 30 } else { s }, i))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| c.items[a.1].sort.cmp(&c.items[b.1].sort)));
    c.shown = scored.into_iter().take(200).map(|s| s.1).collect();
    c.at = 0;
    // The word is already there.
    if let [only] = c.shown[..]
        && c.items[only].insert == typed
    {
        c.shown.clear();
    }
}

/// After a character was typed: open, narrow or close the list.
pub fn typed(ide: &mut Ide, ed: &mut Editor, ch: char) {
    let path = ed.path.clone();
    let word = ch.is_alphanumeric() || ch == '_' || ch == '$';
    let trigger = |code: &Code, can: &str, key: &str| {
        code.all(&path, can)
            .into_iter()
            .any(|i| triggers(&code.servers[i], can, key, ch))
    };
    if trigger(&ide.code, "signatureHelpProvider", "triggerCharacters") {
        ask_later(
            ide,
            ed,
            "signatureHelpProvider",
            "textDocument/signatureHelp",
            |path, _| Ask::Signature { path },
        );
    } else if ch == ')' {
        ed.signature = None;
    }
    let head = ed.carets.primary().head;
    if word {
        if let Some(mut c) = ed.completing.take() {
            let again = c.incomplete;
            rank(ed, &mut c);
            if !c.shown.is_empty() {
                ed.completing = Some(c);
            }
            if !again {
                return;
            }
        }
        let start = ops::word_at(&ed.buffer, head).start;
        let digit = ed.buffer.rope().get_char(start).is_some_and(|c| c.is_ascii_digit());
        let quiet = ed
            .syntax
            .as_ref()
            .is_some_and(|s| s.is_quiet(ed.buffer.rope().char_to_byte(start)));
        let begins = !digit && !quiet && head - start <= 2;
        if begins || ed.completing.is_some() {
            complete(ide, ed, None);
        }
    } else {
        ed.completing = None;
        if trigger(&ide.code, "completionProvider", "triggerCharacters") && !ch.is_whitespace() {
            complete(ide, ed, Some(ch));
        }
    }
}

fn triggers(s: &Server, can: &str, key: &str, ch: char) -> bool {
    let list = s.can[can][key].as_array();
    list.is_some_and(|a| a.iter().any(|t| t.as_str() == Some(&ch.to_string())))
}

/// Asks for completions at the caret.
pub fn complete(ide: &mut Ide, ed: &mut Editor, trigger: Option<char>) {
    let start = ops::word_at(&ed.buffer, ed.carets.primary().head).start;
    let context = match trigger {
        Some(t) => json!({"triggerKind": 2, "triggerCharacter": t.to_string()}),
        None => json!({"triggerKind": 1}),
    };
    send_text(ide, ed);
    ide.code.round += 1;
    let round = ide.code.round;
    let mut params = lsp::place(&ed.path, Pos::of(&ed.buffer, ed.carets.primary().head));
    params["context"] = context;
    let mut asked = false;
    for i in ide.code.all(&ed.path, "completionProvider") {
        if trigger.is_none_or(|t| triggers(&ide.code.servers[i], "completionProvider", "triggerCharacters", t)) {
            let why = Ask::Completion {
                path: ed.path.clone(),
                start,
                round,
            };
            asked |= ide.code.ask_server(i, "textDocument/completion", params.clone(), why);
        }
    }
    // What plugins know, such as the tables of a database.
    let mut items: Vec<lsp::Completion> = Vec::new();
    for f in ide.completers.clone() {
        items.extend(f(ide, ed, start));
    }
    let known = !items.is_empty();
    if !asked && trigger.is_none() {
        items.extend(words(ed, start));
    }
    if known || (!asked && trigger.is_none()) {
        let mut c = Completing {
            start,
            items,
            round,
            ..Completing::default()
        };
        rank(ed, &mut c);
        ed.completing = (!c.shown.is_empty()).then_some(c);
    }
}

pub fn accept(ide: &mut Ide, ed: &mut Editor) {
    let Some(c) = ed.completing.take() else { return };
    let Some(item) = c.shown.get(c.at).map(|i| c.items[*i].clone()) else {
        return;
    };
    let head = ed.carets.primary().head;
    let syntaxes = ide.syntaxes.clone();
    let (mut start, mut text) = match &item.edit {
        Some(e) => (e.range.start.at(&ed.buffer), e.text.clone()),
        None => (c.start, item.insert.clone()),
    };
    if start > head || ed.buffer.line_col(start).0 != ed.buffer.line_col(head).0 {
        start = c.start;
    }
    let mut stop = item.stop.clone();
    if item.snippet && text.contains(['\n', '\t']) {
        let line = ed.buffer.line_col(head).0;
        let from = ed.buffer.pos(line, 0);
        let lead: String = ed
            .buffer
            .rope()
            .slice(from..ops::line_indent(&ed.buffer, line).min(head))
            .into();
        (text, stop) = lsp::indent_snippet(&text, stop, &ed.rules.indent, &lead);
    }
    let before = head - start;
    let extra = lsp::to_edits(&ed.buffer, &item.extra);
    ed.edit(&syntaxes, |b, carets, _| {
        let edits = carets
            .iter()
            .map(|c| Edit::new(c.head.saturating_sub(before)..c.head, text.clone()))
            .collect();
        let places = b.apply(edits, carets, EditKind::Other);
        // A snippet's caret goes to its first stop.
        *carets = Carets::many(
            places
                .into_iter()
                .map(|p| match &stop {
                    Some(s) => Caret::select((p.start + s.start).min(p.end), (p.start + s.end).min(p.end)),
                    None => Caret::at(p.end),
                })
                .collect(),
        );
        // Before the caret, so its place moves along.
        if extra.iter().all(|e| e.range.end <= start) {
            b.apply(extra, carets, EditKind::Other);
        }
    });
    if item.extra.is_empty() && !item.raw.is_null() {
        resolve(ide, ed, item.server, &item.raw, |path| Ask::CompletionExtra { path });
    }
}

/// Fetches the documentation of the chosen item.
pub fn describe(ide: &mut Ide, ed: &mut Editor) {
    let Some(c) = &mut ed.completing else { return };
    let Some(item) = c.shown.get(c.at).map(|i| &c.items[*i]) else {
        return;
    };
    if c.docs.as_ref().is_some_and(|d| d.0 == item.label) || item.raw.is_null() {
        return;
    }
    let (label, raw, server) = (item.label.clone(), item.raw.clone(), item.server);
    c.docs = Some((label.clone(), lsp::markup(&raw["documentation"])));
    resolve(ide, ed, server, &raw, |path| Ask::CompletionDocs { path, label });
}

fn resolve(ide: &mut Ide, ed: &Editor, server: &str, raw: &Value, why: impl FnOnce(PathBuf) -> Ask) {
    if let Some(i) = ide.code.servers.iter().position(|s| s.id == server)
        && ide.code.servers[i].can["completionProvider"]["resolveProvider"] == true
    {
        ide.code
            .ask_server(i, "completionItem/resolve", raw.clone(), why(ed.path.clone()));
    }
}

// ---- questions about a place ------------------------------------------------

fn ask_later(ide: &mut Ide, ed: &Editor, can: &str, method: &str, why: impl FnOnce(PathBuf, usize) -> Ask) -> bool {
    ask_with(ide, ed, can, method, json!({}), why)
}

/// `ed` is out of its tab while it is drawn, so its text is sent from here.
fn ask_with(
    ide: &mut Ide,
    ed: &Editor,
    can: &str,
    method: &str,
    more: Value,
    why: impl FnOnce(PathBuf, usize) -> Ask,
) -> bool {
    send_text(ide, ed);
    let head = ed.carets.primary().head;
    let mut params = lsp::place(&ed.path, Pos::of(&ed.buffer, head));
    if let (Some(p), Value::Object(m)) = (params.as_object_mut(), more) {
        p.extend(m);
    }
    ide.code.ask(&ed.path, can, method, params, why(ed.path.clone(), head))
}

fn send_text(ide: &mut Ide, ed: &Editor) {
    let version = ed.buffer.version() + 1;
    for s in &mut ide.code.servers {
        if let (Some(c), Some(v)) = (&s.client, s.open.get_mut(&ed.path))
            && *v != version
        {
            c.change(&ed.path, version, &ed.buffer.rope().to_string());
            *v = version;
        }
    }
}

pub fn hover(ide: &mut Ide, ed: &mut Editor, pos: usize) {
    let params = lsp::place(&ed.path, Pos::of(&ed.buffer, pos));
    let why = Ask::Hover {
        path: ed.path.clone(),
        pos,
    };
    for i in ide.code.all(&ed.path, "hoverProvider") {
        ide.code
            .ask_server(i, "textDocument/hover", params.clone(), why.clone());
    }
}

fn at_caret(ide: &mut Ide) -> Option<(PathBuf, Value, String)> {
    let path = ide.editor()?.path.clone();
    sync_now(ide, &path);
    let e = ide.editor()?;
    let head = e.carets.primary().head;
    let name = e.buffer.slice(ops::word_at(&e.buffer, head));
    Some((path.clone(), lsp::place(&path, Pos::of(&e.buffer, head)), name))
}

fn no_help(ide: &mut Ide, what: &str) {
    let text = if ide.trusted {
        "No running language server offers this for the file."
    } else {
        "This project is open in safe mode. Trust it to use code help."
    };
    ide.note(Tone::Info, &format!("{what} is not available here"), text);
}

pub fn definition(ide: &mut Ide) {
    let Some((path, place, _)) = at_caret(ide) else { return };
    ide.push_place();
    if !ide.code.ask(
        &path,
        "definitionProvider",
        "textDocument/definition",
        place,
        Ask::Definition,
    ) {
        no_help(ide, "Go to Declaration");
    }
}

/// Quick Documentation: what the server knows of the word at the caret.
pub fn quick_doc(ide: &mut Ide) {
    let Some(path) = ide.editor().map(|e| e.path.clone()) else {
        return;
    };
    if ide.code.all(&path, "hoverProvider").is_empty() {
        return no_help(ide, "Quick Documentation");
    }
    crate::actions::with_editor(ide, |_, e| {
        let head = e.carets.primary().head;
        let word = ops::word_at(&e.buffer, head);
        e.hover = crate::editor::Hover {
            pos: if word.is_empty() { head } else { word.start },
            since: Instant::now().checked_sub(std::time::Duration::from_secs(1)),
            pinned: true,
            ..Default::default()
        };
    });
}

/// Parameter Info: the parameters of the call around the caret.
pub fn parameter_info(ide: &mut Ide) {
    let mut asked = false;
    crate::actions::with_editor(ide, |ide, e| {
        asked = ask_later(
            ide,
            e,
            "signatureHelpProvider",
            "textDocument/signatureHelp",
            |path, _| Ask::Signature { path },
        );
    });
    if !asked {
        no_help(ide, "Parameter Info");
    }
}

/// Go to Implementation and Go to Type Declaration: like the declaration.
pub fn implementation(ide: &mut Ide) {
    go_like_definition(
        ide,
        "implementationProvider",
        "textDocument/implementation",
        "Go to Implementation",
    );
}

pub fn type_definition(ide: &mut Ide) {
    go_like_definition(
        ide,
        "typeDefinitionProvider",
        "textDocument/typeDefinition",
        "Go to Type Declaration",
    );
}

fn go_like_definition(ide: &mut Ide, can: &str, method: &str, what: &str) {
    let Some((path, place, _)) = at_caret(ide) else { return };
    ide.push_place();
    if !ide.code.ask(&path, can, method, place, Ask::Definition) {
        no_help(ide, what);
    }
}

pub fn usages(ide: &mut Ide) {
    let Some((path, mut place, name)) = at_caret(ide) else {
        return;
    };
    place["context"] = json!({"includeDeclaration": true});
    let title = format!("Usages of {name}");
    if ide.code.ask(
        &path,
        "referencesProvider",
        "textDocument/references",
        place,
        Ask::References { name },
    ) {
        ide.found = Found {
            title,
            hits: Vec::new(),
            busy: true,
        };
        ide.show_window("find");
    } else {
        no_help(ide, "Find Usages");
    }
}

/// The name under the caret, if it can be renamed.
pub fn rename_name(ide: &mut Ide) -> Option<String> {
    let (path, _, name) = at_caret(ide)?;
    if !ide.code.can(Some(&path), "renameProvider") {
        no_help(ide, "Rename");
        return None;
    }
    Some(name).filter(|n| !n.is_empty())
}

pub fn rename(ide: &mut Ide, to: &str) {
    if let Some((path, mut place, _)) = at_caret(ide) {
        place["newName"] = json!(to);
        ide.code
            .ask(&path, "renameProvider", "textDocument/rename", place, Ask::Rename);
    }
}

/// The formatter of a plugin that this project wants for the file.
fn formatter(ide: &Ide, path: &Path) -> Option<Formatter> {
    let language = ide.registry.language_of(path)?.id;
    let project = ide.project.as_ref().filter(|_| ide.trusted)?;
    let server = ide.code.can(Some(path), "documentFormattingProvider");
    let list = ide.registry.formatters.iter();
    list.filter(|f| f.languages.contains(&language))
        .find(|f| (f.wanted)(project, server))
        .copied()
}

pub fn can_format(ide: &Ide) -> bool {
    let path = ide.active_path();
    ide.code.can(path.as_deref(), "documentFormattingProvider") || path.is_some_and(|p| formatter(ide, &p).is_some())
}

/// Alt+Enter's list in one step: imports in order, unused ones gone.
pub fn imports(ide: &mut Ide) {
    let Some((path, _, _)) = at_caret(ide) else { return };
    let params = json!({
        "textDocument": {"uri": lsp::to_uri(&path)},
        "range": lsp::range_json(&(Pos::default()..Pos::default())),
        "context": {"diagnostics": [], "only": ["source.organizeImports"]},
    });
    let can = "codeActionProvider";
    if !ide
        .code
        .ask(&path, can, "textDocument/codeAction", params, Ask::Imports)
    {
        no_help(ide, "Optimize Imports");
    }
}

/// For the Symbols tab of Search Everywhere: every ready server is asked, and
/// the answers gather in `ide.live_symbols`. False when no server can answer.
/// The servers that are ready to find symbols in the whole project.
pub fn symbol_servers(ide: &Ide) -> Vec<usize> {
    (0..ide.code.servers.len())
        .filter(|i| {
            let s = &ide.code.servers[*i];
            s.state == ServerState::Ready
                && s.can["workspaceSymbolProvider"] != Value::Null
                && s.can["workspaceSymbolProvider"] != false
        })
        .collect()
}

pub fn live_symbols(ide: &mut Ide, query: &str) -> bool {
    let ready = symbol_servers(ide);
    if ready.is_empty() {
        // Nothing is kept, so the same words are asked again once a server is ready.
        forget_symbols(ide);
        return false;
    }
    if ide.live_symbols.0 == query && ide.live_symbols_asked == ready.len() {
        return true;
    }
    ide.live_symbols = (query.to_string(), Vec::new(), ide.live_symbols.2 + 1);
    ide.live_symbols_asked = ready.len();
    for i in &ready {
        let why = Ask::LiveSymbols { query: query.into() };
        ide.code
            .ask_server(*i, "workspace/symbol", json!({"query": query}), why);
    }
    true
}

/// Symbols are asked anew: the code may have changed, or a server become ready.
pub fn forget_symbols(ide: &mut Ide) {
    ide.live_symbols.0.clear();
    ide.live_symbols.1.clear();
    ide.live_symbols_asked = 0;
}

/// The icon for an LSP symbol kind.
pub fn symbol_icon(kind: u64) -> &'static str {
    match kind {
        5 | 23 => "class",
        6 | 9 => "method",
        10 => "enum",
        11 => "interface",
        12 => "function",
        13 | 14 => "variable",
        26 => "type",
        _ => "field",
    }
}

/// Functions, classes and types of the whole project.
pub fn symbols(ide: &mut Ide, name: &str) {
    let able = |s: &Server| s.state == ServerState::Ready && s.can["workspaceSymbolProvider"] != Value::Null;
    let ready = |s: &Server| able(s) && s.can["workspaceSymbolProvider"] != false;
    let all: Vec<usize> = (0..ide.code.servers.len())
        .filter(|i| ready(&ide.code.servers[*i]))
        .collect();
    let Some(first) = all.first() else {
        no_help(ide, "Go to Symbol");
        return;
    };
    let rest = all[1..].iter().map(|i| ide.code.servers[*i].id).collect();
    let why = Ask::Symbols { name: name.into() };
    ide.code
        .ask_then(*first, "workspace/symbol", json!({"query": name}), why, rest);
}

pub fn format(ide: &mut Ide, save: bool) {
    let Some((path, _, _)) = at_caret(ide) else { return };
    if let (Some(f), Some(project)) = (formatter(ide, &path), ide.project.clone()) {
        let Some(e) = ide.editor() else { return };
        let (text, version, env) = (e.buffer.rope().to_string(), e.buffer.version(), ide.env.clone());
        ide.jobs.run(
            move || ((f.run)(&env, &project, &path, &text), path, text),
            move |ide, (done, path, old)| {
                match done {
                    Ok(new) => {
                        let syntaxes = ide.syntaxes.clone();
                        let e = ide.editor_of(&path);
                        if let Some(e) = e.filter(|e| e.buffer.version() == version && new != old) {
                            e.set_text(&new, &syntaxes);
                        }
                    }
                    Err(e) => ide.note(Tone::Warning, &format!("{} could not format the file", f.name), &e),
                }
                if save {
                    save_path(ide, &path);
                }
            },
        );
        return;
    }
    let Some(e) = ide.editor() else { return };
    let tab = e.rules.indent == "\t";
    let width = daedalus_platform::editorconfig::style_of(&e.path)
        .tab_width()
        .unwrap_or(4);
    let size = if tab { width } else { e.rules.indent.len() };
    let version = e.buffer.version();
    let params =
        json!({"textDocument": {"uri": lsp::to_uri(&path)}, "options": {"tabSize": size, "insertSpaces": !tab}});
    let why = Ask::Format {
        path: path.clone(),
        save,
        version,
    };
    if !ide.code.ask(
        &path,
        "documentFormattingProvider",
        "textDocument/formatting",
        params,
        why,
    ) {
        no_help(ide, "Reformat Code");
    }
}

/// Alt+Enter: what can be done about the code at the caret.
pub fn fixes(ide: &mut Ide) {
    let Some((path, _, _)) = at_caret(ide) else { return };
    let Some(e) = ide.editor_mut() else { return };
    let c = e.carets.primary().range();
    let range = Pos::of(&e.buffer, c.start)..Pos::of(&e.buffer, c.end);
    let mut by_server: HashMap<&'static str, Vec<Value>> = HashMap::new();
    let line = range.start.line;
    // A problem a plugin found brings its own fixes: actions with an edit, in
    // `daedalusFixes` of its raw form.
    let mut own: Vec<(String, Value)> = Vec::new();
    for (server, list) in &e.problems {
        let near: Vec<_> = list
            .iter()
            .filter(|d| d.range.start.line <= line && line <= d.range.end.line)
            .collect();
        for f in near.iter().filter_map(|d| d.raw["daedalusFixes"].as_array()).flatten() {
            own.push((f["title"].as_str().unwrap_or_default().to_string(), f.clone()));
        }
        by_server.insert(server, near.iter().map(|d| d.raw.clone()).collect());
    }
    e.completing = None;
    e.fixes = Some(own);
    e.fix_at = 0;
    for i in 0..ide.code.servers.len() {
        let s = &ide.code.servers[i];
        let v = &s.can["codeActionProvider"];
        if !s.open.contains_key(&path) || !(v.is_object() || v == true) {
            continue;
        }
        let list = by_server.remove(s.id).unwrap_or_default();
        let params = json!({
            "textDocument": {"uri": lsp::to_uri(&path)}, "range": lsp::range_json(&range),
            "context": {"diagnostics": list, "triggerKind": 1},
        });
        ide.code
            .ask_server(i, "textDocument/codeAction", params, Ask::Fixes { path: path.clone() });
    }
}

pub fn choose_fix(ide: &mut Ide, fix: &Value) {
    let id = fix["daedalusServer"].as_str().unwrap_or_default().to_string();
    let Some(i) = ide.code.servers.iter().position(|s| s.id == id) else {
        // A plugin's fix: its edit is all of it.
        if fix["edit"].is_object() {
            ide.apply_edits(lsp::workspace_edit(&fix["edit"]));
        }
        return;
    };
    let can_resolve = ide.code.servers[i].can["codeActionProvider"]["resolveProvider"] == true;
    if fix["edit"].is_null() && fix["command"].is_null() && can_resolve {
        ide.code
            .ask_server(i, "codeAction/resolve", fix.clone(), Ask::ResolveFix);
    } else {
        run_fix(ide, i, fix);
    }
}

fn run_fix(ide: &mut Ide, i: usize, fix: &Value) {
    if fix["edit"].is_object() {
        ide.apply_edits(lsp::workspace_edit(&fix["edit"]));
    }
    // A command, by itself or inside an action. The server runs it.
    let c = if fix["command"].is_object() {
        &fix["command"]
    } else {
        fix
    };
    if let (Some(name), Some(client)) = (c["command"].as_str(), &mut ide.code.servers[i].client) {
        client.request(
            "workspace/executeCommand",
            json!({"command": name, "arguments": c["arguments"]}),
        );
    }
}

/// The lines asked about for the block of 60 lines that begins at `block`.
fn hint_lines(block: usize, lines: usize) -> (usize, usize) {
    (block.saturating_sub(60), (block + 180).min(lines))
}

/// The hints of a reply for the lines `from..to`, in place of those lines' old ones.
/// The other lines keep theirs, for the same text, so a line scrolled past does not
/// lose its hints and get them back, moving its code sideways each time.
fn merge_hints(had: &mut Vec<lsp::InlayHint>, same_text: bool, (from, to): (usize, usize), new: Vec<lsp::InlayHint>) {
    if same_text {
        had.retain(|h| h.pos.line < from || h.pos.line >= to);
    } else {
        had.clear();
    }
    had.extend(new);
    had.sort_by_key(|h| (h.pos.line, h.pos.unit));
}

/// The kinds of hints shown, as bits by [`lsp::InlayHint::kind`].
fn hint_mask(s: &daedalus_platform::settings::Settings) -> u8 {
    u8::from(s.hint_other) | u8::from(s.hint_types) << 1 | u8::from(s.hint_parameters) << 2
}

/// Types and parameter names for the lines in view.
fn hints(ide: &mut Ide) {
    // Other kinds chosen: the hints are asked for again.
    let mask = hint_mask(&ide.settings);
    if let Some(e) = ide.editor_mut()
        && e.hints_mask != mask
    {
        e.hints.clear();
        e.hints_for = None;
        e.hints_mask = mask;
    }
    if !ide.settings.inlay_hints {
        if let Some(e) = ide.editor_mut() {
            e.hints.clear();
            e.hints_for = None;
        }
        return;
    }
    let Some(e) = ide.editor_mut() else { return };
    let (path, version) = (e.path.clone(), e.buffer.version());
    // Asked for more lines than are seen, so scrolling does not ask each time.
    let block = e.visible.start / 60 * 60;
    if e.hints_for == Some((version, block))
        || e.visible.is_empty()
        || e.changed_at.elapsed() < Duration::from_millis(400)
    {
        return;
    }
    let (from, to) = hint_lines(block, e.buffer.len_lines());
    let end = Pos::of(&e.buffer, e.buffer.pos(to, usize::MAX));
    let params = json!({
        "textDocument": {"uri": lsp::to_uri(&path)},
        "range": lsp::range_json(&(Pos { line: from, unit: 0 }..end)),
    });
    let known = ide
        .code
        .servers
        .iter()
        .any(|s| s.open.get(&path) == Some(&(version + 1)));
    if known
        && ide.code.ask(
            &path,
            "inlayHintProvider",
            "textDocument/inlayHint",
            params,
            Ask::Hints {
                path: path.clone(),
                version,
                line: block,
            },
        )
        && let Some(e) = ide.editor_mut()
    {
        e.hints_for = Some((version, block));
    }
}

/// The places that change with the word at the caret (a tag's name and its closing
/// tag's), asked of the language server as the caret moves.
fn linked(ide: &mut Ide) {
    let Some(e) = ide.editor_mut() else { return };
    let (path, version) = (e.path.clone(), e.buffer.version());
    let c = e.carets.primary();
    if e.carets.iter().count() > 1 || e.linked_for == Some((version, c.head)) {
        return;
    }
    let head = c.head;
    // Still in a place known for this text (as one types in it): nothing to ask.
    if let Some((v, places)) = &e.linked
        && *v == version
        && places.iter().any(|r| r.start <= head && head <= r.end)
    {
        e.linked_for = Some((version, head));
        return;
    }
    e.linked = None;
    let place = lsp::place(&path, Pos::of(&e.buffer, head));
    let known = ide
        .code
        .servers
        .iter()
        .any(|s| s.open.get(&path) == Some(&(version + 1)));
    if !known {
        return;
    }
    let why = Ask::Linked {
        path: path.clone(),
        version,
        head,
    };
    ide.code.ask(
        &path,
        "linkedEditingRangeProvider",
        "textDocument/linkedEditingRange",
        place,
        why,
    );
    if let Some(e) = ide.editor_mut() {
        e.linked_for = Some((version, head));
    }
}

/// The colours that are written in the file, shown beside them.
fn colors(ide: &mut Ide) {
    let Some(e) = ide.editor_mut() else { return };
    let (path, version) = (e.path.clone(), e.buffer.version());
    if e.colors_for == Some(version) || e.changed_at.elapsed() < Duration::from_millis(300) {
        return;
    }
    let params = json!({"textDocument": {"uri": lsp::to_uri(&path)}});
    let why = Ask::Colors {
        path: path.clone(),
        version,
    };
    if ide
        .code
        .ask(&path, "colorProvider", "textDocument/documentColor", params, why)
        && let Some(e) = ide.editor_mut()
    {
        e.colors_for = Some(version);
    }
}

/// The worst problem's colour, for marks.
pub fn color(s: Severity) -> egui::Color32 {
    let p = crate::theme::p();
    match s {
        Severity::Error => p.red,
        Severity::Warning => p.yellow,
        Severity::Info => p.blue,
        Severity::Hint => p.faint,
    }
}

/// Ctrl+click: like [`definition`], while the editor is being drawn.
pub fn jump(ide: &mut Ide, ed: &Editor) {
    ask_later(ide, ed, "definitionProvider", "textDocument/definition", |_, _| {
        Ask::Definition
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hint(line: usize) -> lsp::InlayHint {
        lsp::InlayHint {
            pos: Pos { line, unit: 0 },
            label: format!(": {line}"),
            before: false,
            after: false,
            kind: 1,
        }
    }

    #[test]
    fn a_reply_replaces_only_the_hints_of_its_lines() {
        let mut had = vec![hint(5), hint(70), hint(200)];
        merge_hints(&mut had, true, (60, 240), vec![hint(70), hint(230)]);
        let lines: Vec<usize> = had.iter().map(|h| h.pos.line).collect();
        assert_eq!(lines, [5, 70, 230], "line 5 keeps its hint; 200 had none in the reply");
        merge_hints(&mut had, false, (0, 180), vec![hint(1)]);
        assert_eq!(had.len(), 1, "hints of another text are dropped");
    }
}
