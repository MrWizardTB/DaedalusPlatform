//! A client for language servers, and what their answers mean.

use std::io::{BufRead, BufReader, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use daedalus_text::Buffer;
use serde_json::{Value, json};

use crate::env::Env;
use crate::ext::ServerSpec;
use crate::process;

pub enum Incoming {
    /// The server said what it can do.
    Ready(Value),
    Response {
        id: u64,
        result: Result<Value, String>,
    },
    Notification {
        method: String,
        params: Value,
    },
    /// The server wants to change files.
    ApplyEdit(Value),
    Exited(String),
}

enum Out {
    /// Sent at once.
    Now(Value),
    /// Waits until the server is ready.
    Later(Value),
    Ready,
}

/// A running language server.
pub struct Client {
    tx: Sender<Out>,
    next: u64,
    process: u32,
}

impl Client {
    pub fn start(
        spec: &ServerSpec,
        env: &Env,
        root: &Path,
        on: impl Fn(Incoming) + Send + Sync + 'static,
    ) -> Result<Self, String> {
        let launch = (spec.launch)(env).ok_or_else(|| spec.missing.to_string())?;
        let mut child = process::command(env, &launch, root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("{} did not start: {e}", spec.name))?;
        let (Some(stdin), Some(stdout), Some(stderr)) = (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err(format!("{} did not start", spec.name));
        };
        let id = child.id();
        let (tx, rx) = channel();
        std::thread::spawn(move || write_loop(stdin, &rx));
        let last_words = Arc::new(Mutex::new(String::new()));
        let words = last_words.clone();
        std::thread::spawn(move || {
            for l in BufReader::new(stderr).lines().map_while(Result::ok) {
                if let Ok(mut w) = words.lock()
                    && !l.trim().is_empty()
                {
                    *w = l;
                }
            }
        });
        let uri = to_uri(root);
        let name = root.file_name().unwrap_or_default().to_string_lossy();
        let init = json!({
            "processId": std::process::id(),
            "clientInfo": {"name": "Daedalus", "version": env!("CARGO_PKG_VERSION")},
            "rootUri": uri,
            "rootPath": root,
            "workspaceFolders": [{"uri": uri, "name": name}],
            "initializationOptions": (spec.options)(env, root),
            "capabilities": capabilities(),
        });
        tx.send(Out::Now(
            json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": init}),
        ))
        .ok();
        let back = tx.clone();
        let (settings, own) = (spec.settings, spec.answer);
        let server = spec.name;
        std::thread::spawn(move || {
            let mut r = BufReader::new(stdout);
            while let Some(m) = read_message(&mut r) {
                handle(m, &back, settings, own, &on);
            }
            let code = child.wait().ok().and_then(|s| s.code());
            let words = last_words.lock().map(|w| w.clone()).unwrap_or_default();
            on(Incoming::Exited(match code {
                Some(0) => format!("{server} stopped"),
                _ if words.is_empty() => format!("{server} stopped unexpectedly"),
                _ => format!("{server} stopped: {words}"),
            }));
        });
        Ok(Self {
            tx,
            next: 1,
            process: id,
        })
    }

    pub fn request(&mut self, method: &str, params: Value) -> u64 {
        let id = self.next;
        self.next += 1;
        self.tx
            .send(Out::Later(
                json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}),
            ))
            .ok();
        id
    }

    pub fn notify(&self, method: &str, params: Value) {
        self.tx
            .send(Out::Later(
                json!({"jsonrpc": "2.0", "method": method, "params": params}),
            ))
            .ok();
    }

    pub fn open(&self, path: &Path, language: &str, version: u64, text: &str) {
        let doc = json!({"uri": to_uri(path), "languageId": language, "version": version, "text": text});
        self.notify("textDocument/didOpen", json!({"textDocument": doc}));
    }

    pub fn change(&self, path: &Path, version: u64, text: &str) {
        let doc = json!({"uri": to_uri(path), "version": version});
        self.notify(
            "textDocument/didChange",
            json!({"textDocument": doc, "contentChanges": [{"text": text}]}),
        );
    }

    pub fn close(&self, path: &Path) {
        self.notify("textDocument/didClose", json!({"textDocument": {"uri": to_uri(path)}}));
    }

    pub fn save(&self, path: &Path) {
        self.notify("textDocument/didSave", json!({"textDocument": {"uri": to_uri(path)}}));
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let id = self.next;
        self.tx
            .send(Out::Later(json!({"jsonrpc": "2.0", "id": id, "method": "shutdown"})))
            .ok();
        self.tx
            .send(Out::Later(json!({"jsonrpc": "2.0", "method": "exit"})))
            .ok();
        let process = self.process;
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(400));
            process::kill_tree(process);
        });
    }
}

fn write_loop(mut stdin: impl Write, rx: &Receiver<Out>) {
    let mut waiting = Some(Vec::new());
    let mut send = |v: &Value| {
        let body = v.to_string();
        write!(stdin, "Content-Length: {}\r\n\r\n{body}", body.len())
            .and_then(|()| stdin.flush())
            .is_ok()
    };
    for o in rx {
        let ok = match o {
            Out::Now(v) => send(&v),
            Out::Later(v) => match &mut waiting {
                Some(w) => {
                    w.push(v);
                    true
                }
                None => send(&v),
            },
            Out::Ready => {
                send(&json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}))
                    && waiting.take().unwrap_or_default().iter().all(&mut send)
            }
        };
        if !ok {
            return;
        }
    }
}

fn read_message(r: &mut impl BufRead) -> Option<Value> {
    const MAX: usize = 256 * 1024 * 1024;
    let mut len = 0;
    loop {
        let mut line = String::new();
        if r.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let line = line.trim();
        if line.is_empty() {
            if len == 0 {
                continue;
            }
            break;
        }
        if let Some((k, v)) = line.split_once(':')
            && k.eq_ignore_ascii_case("content-length")
        {
            len = v.trim().parse().ok().filter(|n| *n < MAX)?;
        }
    }
    let mut body = vec![0; len];
    r.read_exact(&mut body).ok()?;
    Some(serde_json::from_slice(&body).unwrap_or(Value::Null))
}

fn handle(
    mut m: Value,
    back: &Sender<Out>,
    settings: fn(&str) -> Value,
    own: fn(&str, &Value) -> Option<Value>,
    on: &impl Fn(Incoming),
) {
    let method = m["method"].as_str().map(str::to_string);
    let params = m["params"].take();
    match (method, m.get("id").cloned()) {
        (Some(method), Some(id)) => {
            let result = match method.as_str() {
                "workspace/configuration" => {
                    let items = params["items"].as_array().cloned().unwrap_or_default();
                    items
                        .iter()
                        .map(|i| settings(i["section"].as_str().unwrap_or_default()))
                        .collect()
                }
                "workspace/applyEdit" => {
                    on(Incoming::ApplyEdit(params["edit"].clone()));
                    json!({"applied": true})
                }
                "workspace/diagnostic/refresh" => {
                    on(Incoming::Notification {
                        method: method.clone(),
                        params: Value::Null,
                    });
                    Value::Null
                }
                _ => own(&method, &params).unwrap_or_default(),
            };
            back.send(Out::Now(json!({"jsonrpc": "2.0", "id": id, "result": result})))
                .ok();
        }
        (Some(method), None) => on(Incoming::Notification { method, params }),
        (None, Some(id)) => {
            let id = id.as_u64().unwrap_or(u64::MAX);
            let result = match m.get("error") {
                Some(e) => Err(e["message"]
                    .as_str()
                    .unwrap_or("The language server reported an error")
                    .to_string()),
                None => Ok(m["result"].take()),
            };
            if id == 0 {
                back.send(Out::Ready).ok();
                match result {
                    Ok(mut r) => on(Incoming::Ready(r["capabilities"].take())),
                    Err(e) => on(Incoming::Exited(e)),
                }
            } else {
                on(Incoming::Response { id, result });
            }
        }
        (None, None) => {}
    }
}

fn capabilities() -> Value {
    json!({
        "general": {"positionEncodings": ["utf-16"]},
        "window": {"workDoneProgress": true},
        "workspace": {
            "applyEdit": true, "configuration": true, "workspaceFolders": true,
            "workspaceEdit": {"documentChanges": true},
            "didChangeConfiguration": {"dynamicRegistration": false}, "symbol": {},
            "diagnostics": {"refreshSupport": true},
        },
        "textDocument": {
            "synchronization": {"didSave": true},
            "publishDiagnostics": {"relatedInformation": false, "tagSupport": {"valueSet": [1, 2]}},
            "completion": {
                "contextSupport": true,
                "completionItem": {
                    // Snippets are put in as plain text with the caret at their first stop;
                    // the CSS, HTML and JSON servers offer completion only to editors that take them.
                    "snippetSupport": true, "documentationFormat": ["plaintext", "markdown"],
                    "insertReplaceSupport": false,
                    "resolveSupport": {"properties": ["documentation", "detail", "additionalTextEdits"]},
                },
            },
            "hover": {"contentFormat": ["markdown", "plaintext"]},
            "signatureHelp": {"signatureInformation": {"parameterInformation": {"labelOffsetSupport": true}, "activeParameterSupport": true}},
            "definition": {"linkSupport": true}, "references": {}, "rename": {"prepareSupport": false},
            "typeDefinition": {"linkSupport": true}, "implementation": {"linkSupport": true},
            "formatting": {}, "rangeFormatting": {}, "inlayHint": {}, "diagnostic": {}, "colorProvider": {},
            "codeAction": {
                "codeActionLiteralSupport": {"codeActionKind": {"valueSet": ["quickfix", "refactor", "source"]}},
                "resolveSupport": {"properties": ["edit"]}, "dataSupport": true,
            },
        },
    })
}

pub fn to_uri(path: &Path) -> String {
    let mut out = String::from("file://");
    let text = path.to_string_lossy().replace('\\', "/");
    if !text.starts_with('/') {
        out.push('/');
    }
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn from_uri(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let mut bytes = Vec::with_capacity(rest.len());
    let mut it = rest.bytes();
    while let Some(b) = it.next() {
        if b == b'%' {
            let hex = [it.next()?, it.next()?];
            bytes.push(u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?);
        } else {
            bytes.push(b);
        }
    }
    let text = String::from_utf8(bytes).ok()?;
    let windows = text.as_bytes().get(2) == Some(&b':');
    Some(PathBuf::from(if windows { &text[1..] } else { &text }))
}

/// A place in a text as the server counts: line and UTF-16 column.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pos {
    pub line: usize,
    pub unit: usize,
}

impl Pos {
    pub fn read(v: &Value) -> Self {
        let n = |k: &str| v[k].as_u64().unwrap_or(0) as usize;
        Self {
            line: n("line"),
            unit: n("character"),
        }
    }

    pub fn of(b: &Buffer, pos: usize) -> Self {
        let (line, unit) = b.to_utf16(pos);
        Self { line, unit }
    }

    pub fn json(self) -> Value {
        json!({"line": self.line, "character": self.unit})
    }

    pub fn at(self, b: &Buffer) -> usize {
        b.from_utf16(self.line, self.unit)
    }
}

pub fn read_range(v: &Value) -> Range<Pos> {
    Pos::read(&v["start"])..Pos::read(&v["end"])
}

pub fn range_json(r: &Range<Pos>) -> Value {
    json!({"start": r.start.json(), "end": r.end.json()})
}

/// The parameters of a request about one place in a file.
pub fn place(path: &Path, pos: Pos) -> Value {
    json!({"textDocument": {"uri": to_uri(path)}, "position": pos.json()})
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warning,
    Info,
    Hint,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Diagnostic {
    pub range: Range<Pos>,
    pub severity: Severity,
    pub message: String,
    pub source: String,
    pub code: String,
    /// Code nobody uses: drawn grey.
    pub unused: bool,
    /// As the server sent it, to ask for fixes.
    pub raw: Value,
}

/// Pushed by the server, or its answer when it was asked.
pub fn diagnostics(params: &Value) -> Vec<Diagnostic> {
    let list = params["diagnostics"]
        .as_array()
        .or(params["items"].as_array())
        .map(Vec::as_slice)
        .unwrap_or_default();
    list.iter()
        .map(|d| Diagnostic {
            range: read_range(&d["range"]),
            severity: match d["severity"].as_u64() {
                Some(1) | None => Severity::Error,
                Some(2) => Severity::Warning,
                Some(3) => Severity::Info,
                _ => Severity::Hint,
            },
            message: d["message"].as_str().unwrap_or_default().to_string(),
            source: d["source"].as_str().unwrap_or_default().to_string(),
            code: d["code"].as_str().map_or_else(
                || d["code"].as_i64().map(|c| c.to_string()).unwrap_or_default(),
                str::to_string,
            ),
            unused: d["tags"].as_array().is_some_and(|t| t.iter().any(|t| t == 1)),
            raw: d.clone(),
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    pub path: PathBuf,
    pub range: Range<Pos>,
}

/// One location, a list, or a list of links: all are the same to us.
pub fn locations(v: &Value) -> Vec<Location> {
    let one = |v: &Value| {
        let uri = v["uri"].as_str().or(v["targetUri"].as_str())?;
        let range = if v["range"].is_object() {
            &v["range"]
        } else {
            &v["targetSelectionRange"]
        };
        Some(Location {
            path: from_uri(uri)?,
            range: read_range(range),
        })
    };
    match v {
        Value::Array(a) => a.iter().filter_map(one).collect(),
        Value::Object(_) => one(v).into_iter().collect(),
        _ => Vec::new(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextEdit {
    pub range: Range<Pos>,
    pub text: String,
}

pub fn text_edits(v: &Value) -> Vec<TextEdit> {
    let list = v.as_array().map(Vec::as_slice).unwrap_or_default();
    list.iter()
        .map(|e| TextEdit {
            range: read_range(&e["range"]),
            text: e["newText"].as_str().unwrap_or_default().to_string(),
        })
        .collect()
}

/// The edits of each file.
pub fn workspace_edit(v: &Value) -> Vec<(PathBuf, Vec<TextEdit>)> {
    let mut out = Vec::new();
    if let Some(list) = v["documentChanges"].as_array() {
        for d in list {
            if let Some(p) = d["textDocument"]["uri"].as_str().and_then(from_uri) {
                out.push((p, text_edits(&d["edits"])));
            }
        }
    } else if let Some(map) = v["changes"].as_object() {
        for (uri, edits) in map {
            if let Some(p) = from_uri(uri) {
                out.push((p, text_edits(edits)));
            }
        }
    }
    out
}

/// The edits in characters of `b`, without overlaps.
pub fn to_edits(b: &Buffer, edits: &[TextEdit]) -> Vec<daedalus_text::Edit> {
    let mut out: Vec<daedalus_text::Edit> = edits
        .iter()
        .map(|e| {
            let r = e.range.start.at(b)..e.range.end.at(b);
            daedalus_text::Edit::new(r.start..r.end.max(r.start), e.text.replace("\r\n", "\n"))
        })
        .collect();
    out.sort_by_key(|e| (e.range.start, e.range.end));
    let mut end = 0;
    out.retain(|e| {
        let ok = e.range.start >= end;
        end = end.max(e.range.end);
        ok
    });
    // Two inserts at one place become one edit.
    let mut merged: Vec<daedalus_text::Edit> = Vec::new();
    for e in out {
        match merged.last_mut() {
            Some(l) if l.range == e.range && e.range.is_empty() => l.text.push_str(&e.text),
            _ => merged.push(e),
        }
    }
    merged
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Completion {
    pub label: String,
    pub detail: String,
    /// The icon that fits its kind.
    pub kind: &'static str,
    pub insert: String,
    pub filter: String,
    pub sort: String,
    pub edit: Option<TextEdit>,
    pub extra: Vec<TextEdit>,
    pub deprecated: bool,
    pub raw: Value,
    /// The server that offered it.
    pub server: &'static str,
    /// Characters from the snippet's first stop to the end of the text: the caret
    /// goes back that far after it is put in ("display: $1;" leaves it before ";").
    pub back: usize,
}

/// The items, and whether typing on needs a new question.
pub fn completions(v: &Value) -> (Vec<Completion>, bool) {
    let more = v["isIncomplete"].as_bool().unwrap_or(false);
    let list = v
        .as_array()
        .or(v["items"].as_array())
        .map(Vec::as_slice)
        .unwrap_or_default();
    let read = |i: &Value| {
        let label = i["label"].as_str().unwrap_or_default().to_string();
        let text = |k: &str| i[k].as_str().map(str::to_string);
        let edit = i["textEdit"].is_object().then(|| {
            let e = &i["textEdit"];
            let r = if e["range"].is_object() {
                &e["range"]
            } else {
                &e["insert"]
            };
            TextEdit {
                range: read_range(r),
                text: e["newText"].as_str().unwrap_or_default().to_string(),
            }
        });
        let snippet = i["insertTextFormat"].as_u64() == Some(2);
        let plain = |t: String| if snippet { strip_snippet(&t) } else { t };
        let source = edit
            .as_ref()
            .map(|e| e.text.clone())
            .or_else(|| text("insertText"))
            .unwrap_or_default();
        let back = if snippet {
            let (t, stop) = snippet_text(&source);
            stop.map_or(0, |s| t.chars().count() - s)
        } else {
            0
        };
        Completion {
            detail: text("detail")
                .or_else(|| i["labelDetails"]["description"].as_str().map(str::to_string))
                .unwrap_or_default(),
            kind: match i["kind"].as_u64() {
                Some(2 | 4) => "method",
                Some(3) => "function",
                Some(5 | 10) => "field",
                Some(6) => "variable",
                Some(7 | 9) => "class",
                Some(8) => "interface",
                Some(13 | 20) => "enum",
                Some(14) => "keyword",
                Some(15) => "snippet",
                Some(17) => "file",
                Some(19) => "folder",
                Some(21) => "constant",
                Some(22 | 25) => "type",
                _ => "text",
            },
            insert: plain(text("insertText").unwrap_or_else(|| label.clone())),
            filter: text("filterText").unwrap_or_else(|| label.clone()),
            sort: text("sortText").unwrap_or_else(|| label.clone()),
            edit: edit.map(|e| TextEdit {
                text: plain(e.text),
                ..e
            }),
            extra: text_edits(&i["additionalTextEdits"]),
            deprecated: i["tags"].as_array().is_some_and(|t| t.iter().any(|t| t == 1))
                || i["deprecated"].as_bool().unwrap_or(false),
            label,
            raw: i.clone(),
            server: "",
            back,
        }
    };
    (list.iter().map(read).collect(), more)
}

/// "${1:name}" becomes "name" and "$0" goes away.
pub fn strip_snippet(s: &str) -> String {
    snippet_text(s).0
}

/// The plain text of a snippet, and where its first stop is in it (in characters):
/// stop 1 if there is one, else the lowest, with $0 last.
pub fn snippet_text(s: &str) -> (String, Option<usize>) {
    let mut out = String::new();
    let mut n = 0;
    let mut best: Option<(u32, usize)> = None;
    let mut seen = |stop: u32, at: usize| {
        let rank = if stop == 0 { u32::MAX } else { stop };
        if best.is_none_or(|b| rank < b.0) {
            best = Some((rank, at));
        }
    };
    let mut it = s.chars().peekable();
    let number = |it: &mut std::iter::Peekable<std::str::Chars>| {
        let mut v = 0u32;
        while let Some(d) = it.next_if(char::is_ascii_digit) {
            v = v.saturating_mul(10).saturating_add(d.to_digit(10).unwrap_or(0));
        }
        v
    };
    while let Some(c) = it.next() {
        match c {
            '\\' => {
                if let Some(x) = it.next() {
                    out.push(x);
                    n += 1;
                }
            }
            '$' if it.peek().is_some_and(char::is_ascii_digit) => seen(number(&mut it), n),
            '$' if it.peek() == Some(&'{') => {
                it.next();
                seen(number(&mut it), n);
                it.next_if(|c| *c == ':' || *c == '|');
            }
            '}' if s.contains("${") => {}
            _ => {
                out.push(c);
                n += 1;
            }
        }
    }
    (out, best.map(|b| b.1))
}

/// The text of a hover or of documentation, whatever form it has.
pub fn markup(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a
            .iter()
            .map(markup)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n"),
        Value::Object(_) => match (v["language"].as_str(), v["value"].as_str()) {
            (Some(l), Some(t)) => format!("```{l}\n{t}\n```"),
            (None, Some(t)) => t.to_string(),
            _ => String::new(),
        },
        _ => String::new(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signature {
    pub label: String,
    /// Characters of the parameter being typed.
    pub active: Option<Range<usize>>,
}

pub fn signature(v: &Value) -> Option<Signature> {
    let list = v["signatures"].as_array()?;
    let s = list
        .get(v["activeSignature"].as_u64().unwrap_or(0) as usize)
        .or(list.first())?;
    let label = s["label"].as_str()?.to_string();
    let n = s["activeParameter"]
        .as_u64()
        .or(v["activeParameter"].as_u64())
        .unwrap_or(0) as usize;
    let active = s["parameters"].get(n).and_then(|p| match &p["label"] {
        Value::String(t) => {
            let at = label.find(t.as_str())?;
            let start = label[..at].chars().count();
            Some(start..start + t.chars().count())
        }
        Value::Array(a) => Some(a.first()?.as_u64()? as usize..a.get(1)?.as_u64()? as usize),
        _ => None,
    });
    Some(Signature { label, active })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlayHint {
    pub pos: Pos,
    pub label: String,
    pub before: bool,
    pub after: bool,
}

pub fn inlay_hints(v: &Value) -> Vec<InlayHint> {
    let list = v.as_array().map(Vec::as_slice).unwrap_or_default();
    list.iter()
        .map(|h| InlayHint {
            pos: Pos::read(&h["position"]),
            label: match &h["label"] {
                Value::Array(p) => p.iter().filter_map(|p| p["value"].as_str()).collect(),
                l => l.as_str().unwrap_or_default().to_string(),
            },
            before: h["paddingLeft"].as_bool().unwrap_or(false),
            after: h["paddingRight"].as_bool().unwrap_or(false),
        })
        // The name of "all the others" says nothing about a value.
        .filter(|h| !h.label.starts_with("..."))
        .collect()
}

/// A colour written in the code, and where.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorAt {
    pub pos: Pos,
    pub rgba: [u8; 4],
}

pub fn colors(v: &Value) -> Vec<ColorAt> {
    let list = v.as_array().map(Vec::as_slice).unwrap_or_default();
    list.iter()
        .map(|c| ColorAt {
            pos: Pos::read(&c["range"]["start"]),
            rgba: ["red", "green", "blue", "alpha"]
                .map(|k| (c["color"][k].as_f64().unwrap_or(1.0).clamp(0.0, 1.0) * 255.0).round() as u8),
        })
        .collect()
}

/// Names in the whole project, with the text to show for each.
/// Workspace symbols: name (with its container), place, and the LSP kind number.
pub fn symbols(v: &Value) -> Vec<(String, Location, u64)> {
    let list = v.as_array().map(Vec::as_slice).unwrap_or_default();
    list.iter()
        .filter_map(|s| {
            let l = locations(&s["location"]).pop()?;
            let name = s["name"].as_str()?;
            let kind = s["kind"].as_u64().unwrap_or(0);
            Some(match s["containerName"].as_str().filter(|c| !c.is_empty()) {
                Some(c) => (format!("{name}  in {c}"), l, kind),
                None => (name.to_string(), l, kind),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_and_uris_go_both_ways() {
        let p = Path::new("/home/a b/ü/x.ts");
        assert_eq!(to_uri(p), "file:///home/a%20b/%C3%BC/x.ts");
        assert_eq!(from_uri(&to_uri(p)).as_deref(), Some(p));
        assert_eq!(from_uri("file:///c%3A/x"), Some(PathBuf::from("c:/x")));
        assert_eq!(from_uri("http://x"), None);
    }

    #[test]
    fn messages_are_read_whole() {
        let text = "Content-Length: 7\r\nX: y\r\n\r\n{\"a\":1}Content-Length: 2\r\n\r\n{}";
        let mut r = BufReader::new(text.as_bytes());
        assert_eq!(read_message(&mut r), Some(json!({"a": 1})));
        assert_eq!(read_message(&mut r), Some(json!({})));
        assert_eq!(read_message(&mut r), None);
    }

    #[test]
    fn messages_wait_until_the_server_is_ready() {
        let (tx, rx) = channel();
        for o in [
            Out::Now(json!(1)),
            Out::Later(json!(2)),
            Out::Ready,
            Out::Later(json!(3)),
        ] {
            tx.send(o).expect("sent");
        }
        drop(tx);
        let mut out = Vec::new();
        write_loop(&mut out, &rx);
        let mut r = BufReader::new(out.as_slice());
        let all: Vec<Value> = std::iter::from_fn(|| read_message(&mut r)).collect();
        assert_eq!(all[0], json!(1));
        assert_eq!(all[1]["method"], "initialized");
        assert_eq!(all[2..], [json!(2), json!(3)]);
    }

    #[test]
    fn edits_from_a_server_become_ours() {
        let b = Buffer::new("let a = 1\nlet b");
        let r = |a, b, c, d| Pos { line: a, unit: b }..Pos { line: c, unit: d };
        let e = |range, t: &str| TextEdit { range, text: t.into() };
        let got = to_edits(
            &b,
            &[e(r(1, 4, 1, 5), "x"), e(r(0, 0, 0, 0), "1"), e(r(0, 0, 0, 0), "2")],
        );
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].text, "12");
        assert_eq!(got[1].range, 14..15);
    }

    #[test]
    fn snippets_become_text() {
        assert_eq!(snippet_text("display: $1;"), ("display: ;".to_string(), Some(9)));
        assert_eq!(snippet_text("<div>$0</div>"), ("<div></div>".to_string(), Some(5)));
        assert_eq!(snippet_text("f(${2:b}, ${1:a})$0"), ("f(b, a)".to_string(), Some(5)));
        assert_eq!(snippet_text("plain"), ("plain".to_string(), None));
        assert_eq!(strip_snippet("for (${1:i}) {$0}"), "for (i) {");
        assert_eq!(strip_snippet("a\\$b"), "a$b");
        assert_eq!(strip_snippet("plain}"), "plain}");
    }

    #[test]
    fn the_active_parameter_is_found() {
        let v = json!({"signatures": [{"label": "f(a: x, b: y)", "parameters": [{"label": "a: x"}, {"label": [8, 12]}]}], "activeParameter": 1});
        assert_eq!(signature(&v).and_then(|s| s.active), Some(8..12));
    }
}
