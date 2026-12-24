//! Models of other companies, reached over the internet with the user's own key:
//! OpenRouter (many companies' models behind one key), Anthropic (Claude) and Google
//! (Gemini). Nothing goes to them unless the user chose one for the Assistant; code
//! offered as you type stays on the computer unless the user allows it too.
//!
//! Requests go through curl. The key and the question are given to it on its input,
//! never on its command line, where other programs of the computer could read them.

use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use daedalus_platform::env::Env;
use serde_json::{Value, json};

use crate::client::CANCELLED;
use crate::server::Message;

/// The longest answer asked for, in tokens: a long explanation or a whole file.
pub const MOST: usize = 16_000;
/// Anthropic's API version.
const ANTHROPIC_VERSION: &str = "2026-10-21";
/// Claude models that decline some requests (security, biology) and can hand them to
/// another Claude model instead, on Anthropic's side.
const WITH_FALLBACK: [&str; 7] = [
    "claude-fable-5-2",
    "claude-fable-5-1",
    "claude-opus-5-6",
    "claude-opus-5-5",
    "claude-opus-5",
    "claude-sonnet-5-6",
    "claude-sonnet-5-5",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    OpenRouter,
    Anthropic,
    Google,
}

pub const PROVIDERS: [Provider; 3] = [Provider::OpenRouter, Provider::Anthropic, Provider::Google];

impl Provider {
    /// Stable, for the settings.
    pub fn id(self) -> &'static str {
        match self {
            Self::OpenRouter => "openrouter",
            Self::Anthropic => "anthropic",
            Self::Google => "google",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::OpenRouter => "OpenRouter",
            Self::Anthropic => "Anthropic",
            Self::Google => "Google Gemini",
        }
    }
    pub fn by_id(id: &str) -> Option<Self> {
        PROVIDERS.into_iter().find(|p| p.id() == id)
    }
    /// The variables a key is also taken from, when none is saved in the settings.
    pub fn variables(self) -> &'static [&'static str] {
        match self {
            Self::OpenRouter => &["OPENROUTER_API_KEY"],
            Self::Anthropic => &["ANTHROPIC_API_KEY"],
            Self::Google => &["GEMINI_API_KEY", "GOOGLE_API_KEY"],
        }
    }
    /// Where a key is made.
    pub fn key_page(self) -> &'static str {
        match self {
            Self::OpenRouter => "https://openrouter.ai/settings/keys",
            Self::Anthropic => "https://platform.claude.com/settings/keys",
            Self::Google => "https://aistudio.google.com/apikey",
        }
    }
    /// The model used until another is chosen; none where the list changes too often.
    pub fn first_model(self) -> &'static str {
        match self {
            Self::Anthropic => "claude-opus-5-6",
            Self::OpenRouter | Self::Google => "",
        }
    }
    fn base(self) -> &'static str {
        match self {
            Self::OpenRouter => "https://openrouter.ai/api/v1",
            Self::Anthropic => "https://api.anthropic.com/v1",
            Self::Google => "https://generativelanguage.googleapis.com/v1beta",
        }
    }
}

// ---- keys

/// Where the keys are kept: apart from the settings, which people copy and show, and
/// readable by the user only. It is not encrypted.
pub fn keys_file(env: &Env) -> PathBuf {
    env.config.join("ai-keys.json")
}

/// Where a key came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyFrom {
    Settings,
    Variable(&'static str),
}

fn saved_keys(env: &Env) -> serde_json::Map<String, Value> {
    std::fs::read_to_string(keys_file(env))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

/// The key of a company: the one saved in the settings, else one of its variables.
pub fn key(env: &Env, p: Provider) -> Option<(String, KeyFrom)> {
    if let Some(k) = saved_keys(env).get(p.id()).and_then(Value::as_str)
        && !k.trim().is_empty()
    {
        return Some((k.trim().to_string(), KeyFrom::Settings));
    }
    p.variables().iter().find_map(|v| {
        std::env::var(v)
            .ok()
            .filter(|k| !k.trim().is_empty())
            .map(|k| (k.trim().to_string(), KeyFrom::Variable(v)))
    })
}

/// Saves a key; an empty one is removed.
pub fn set_key(env: &Env, p: Provider, key: &str) -> Result<(), String> {
    let key = key.trim();
    if key.chars().any(char::is_control) || key.contains('"') || key.contains('\\') {
        return Err("A key has no spaces, quotes or line breaks: paste it again.".into());
    }
    let mut all = saved_keys(env);
    if key.is_empty() {
        all.remove(p.id());
    } else {
        all.insert(p.id().into(), Value::String(key.into()));
    }
    let file = keys_file(env);
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string_pretty(&Value::Object(all)).map_err(|e| e.to_string())?;
    // Written beside it, readable by the user only, then put in its place.
    let new = file.with_extension("json.new");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut f = options.open(&new).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        f.set_permissions(std::fs::Permissions::from_mode(0o600))
            .map_err(|e| e.to_string())?;
    }
    f.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    drop(f);
    std::fs::rename(&new, &file).map_err(|e| e.to_string())
}

/// A key shown without giving it away: its start and end.
pub fn masked(key: &str) -> String {
    let n = key.chars().count();
    if n <= 10 {
        return "•".repeat(n.max(4));
    }
    let start: String = key.chars().take(6).collect();
    let end: String = key.chars().skip(n - 4).collect();
    format!("{start}…{end}")
}

// ---- requests

/// What is sent: where, its headers, and the question.
#[derive(Debug)]
pub struct Request {
    pub url: String,
    pub headers: Vec<String>,
    pub body: Value,
}

/// The system text apart, and the conversation as the companies want it: no empty
/// turns, and never two of the same side one after the other.
fn split(messages: &[Message]) -> (String, Vec<(String, String)>) {
    let mut system = Vec::new();
    let mut turns: Vec<(String, String)> = Vec::new();
    for m in messages {
        if m.role == "system" {
            system.push(m.content.clone());
            continue;
        }
        if m.content.trim().is_empty() {
            continue;
        }
        let role = if m.role == "assistant" { "assistant" } else { "user" };
        match turns.last_mut() {
            Some((r, text)) if r == role => {
                text.push_str("\n\n");
                text.push_str(&m.content);
            }
            _ => turns.push((role.into(), m.content.clone())),
        }
    }
    // The question comes first: an answer the model gave before it is left out.
    while turns.first().is_some_and(|(r, _)| r == "assistant") {
        turns.remove(0);
    }
    (system.join("\n\n"), turns)
}

pub fn request(p: Provider, base: &str, key: &str, model: &str, messages: &[Message], most: usize) -> Request {
    let (system, turns) = split(messages);
    match p {
        Provider::OpenRouter => {
            let mut all = Vec::new();
            if !system.is_empty() {
                all.push(json!({"role": "system", "content": system}));
            }
            all.extend(turns.iter().map(|(r, c)| json!({"role": r, "content": c})));
            Request {
                url: format!("{base}/chat/completions"),
                headers: vec![
                    format!("Authorization: Bearer {key}"),
                    "Content-Type: application/json".into(),
                    "X-Title: Daedalus IDE".into(),
                ],
                body: json!({"model": model, "messages": all, "stream": true, "max_tokens": most}),
            }
        }
        Provider::Anthropic => {
            let mut body = json!({
                "model": model,
                "max_tokens": most,
                "stream": true,
                "messages": turns.iter().map(|(r, c)| json!({"role": r, "content": c})).collect::<Vec<_>>(),
            });
            if !system.is_empty() {
                body["system"] = json!(system);
            }
            let mut headers = vec![
                format!("x-api-key: {key}"),
                format!("anthropic-version: {ANTHROPIC_VERSION}"),
                "Content-Type: application/json".into(),
            ];
            if WITH_FALLBACK.contains(&model) {
                headers.push("anthropic-beta: server-side-fallback-2026-07-01".into());
                body["fallbacks"] = json!("default");
            }
            Request {
                url: format!("{base}/messages"),
                headers,
                body,
            }
        }
        Provider::Google => {
            let contents: Vec<Value> = turns
                .iter()
                .map(|(r, c)| json!({"role": if r == "assistant" { "model" } else { "user" }, "parts": [{"text": c}]}))
                .collect();
            let mut body = json!({"contents": contents, "generationConfig": {"maxOutputTokens": most}});
            if !system.is_empty() {
                body["systemInstruction"] = json!({"parts": [{"text": system}]});
            }
            let model = model.strip_prefix("models/").unwrap_or(model);
            Request {
                url: format!("{base}/models/{model}:streamGenerateContent?alt=sse"),
                headers: vec![
                    format!("x-goog-api-key: {key}"),
                    "Content-Type: application/json".into(),
                ],
                body,
            }
        }
    }
}

/// What a line of the answer says.
#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    Text(String),
    /// The end, with why it ended early when it did.
    End(Option<String>),
    Error(String),
}

/// Reads one line of the answer (server-sent events). `kind` keeps Anthropic's event
/// name between its lines.
pub fn line(p: Provider, kind: &mut String, line: &str) -> Vec<Event> {
    let line = line.trim_end_matches(['\r', '\n']);
    if let Some(k) = line.strip_prefix("event:") {
        *kind = k.trim().to_string();
        return Vec::new();
    }
    // Comments (": OPENROUTER PROCESSING") and blank lines keep the connection alive.
    let Some(data) = line.strip_prefix("data:") else {
        return match serde_json::from_str::<Value>(line) {
            // An error that came as a whole answer, not as events.
            Ok(v) if v.get("error").is_some() => vec![Event::Error(error_text(&v))],
            _ => Vec::new(),
        };
    };
    let data = data.trim();
    if data == "[DONE]" {
        return vec![Event::End(None)];
    }
    let Ok(v) = serde_json::from_str::<Value>(data) else {
        return Vec::new();
    };
    if v.get("error").is_some() || v["type"] == "error" {
        return vec![Event::Error(error_text(&v))];
    }
    let mut out = Vec::new();
    match p {
        Provider::OpenRouter => {
            let c = &v["choices"][0];
            if let Some(t) = c["delta"]["content"].as_str()
                && !t.is_empty()
            {
                out.push(Event::Text(t.into()));
            }
            match c["finish_reason"].as_str() {
                Some("length") => out.push(Event::End(Some(LONG.into()))),
                Some("content_filter") => out.push(Event::End(Some(DECLINED.into()))),
                Some("error") => out.push(Event::Error("The model stopped with an error.".into())),
                _ => {}
            }
        }
        Provider::Anthropic => match v["type"].as_str().unwrap_or(kind) {
            "content_block_delta" => {
                if v["delta"]["type"] == "text_delta"
                    && let Some(t) = v["delta"]["text"].as_str()
                {
                    out.push(Event::Text(t.into()));
                }
            }
            "message_delta" => match v["delta"]["stop_reason"].as_str() {
                Some("max_tokens") => out.push(Event::End(Some(LONG.into()))),
                Some("refusal") => out.push(Event::End(Some(DECLINED.into()))),
                _ => {}
            },
            "message_stop" => out.push(Event::End(None)),
            _ => {}
        },
        Provider::Google => {
            if let Some(why) = v["promptFeedback"]["blockReason"].as_str() {
                out.push(Event::End(Some(format!(
                    "Google declined the question ({why}).",
                    why = why.to_lowercase()
                ))));
                return out;
            }
            let c = &v["candidates"][0];
            if let Some(parts) = c["content"]["parts"].as_array() {
                for part in parts {
                    // Thoughts the model shows are not part of the answer.
                    if part["thought"] == true {
                        continue;
                    }
                    if let Some(t) = part["text"].as_str()
                        && !t.is_empty()
                    {
                        out.push(Event::Text(t.into()));
                    }
                }
            }
            match c["finishReason"].as_str() {
                Some("STOP") => out.push(Event::End(None)),
                Some("MAX_TOKENS") => out.push(Event::End(Some(LONG.into()))),
                Some("SAFETY" | "RECITATION" | "PROHIBITED_CONTENT" | "BLOCKLIST" | "SPII") => {
                    out.push(Event::End(Some(DECLINED.into())));
                }
                Some(_) | None => {}
            }
        }
    }
    out
}

const LONG: &str = "The answer reached its longest length and was cut there.";
const DECLINED: &str = "The model declined to answer this.";

/// The message of an error the company sent.
fn error_text(v: &Value) -> String {
    let e = &v["error"];
    let message = e["message"]
        .as_str()
        .or_else(|| e.as_str())
        .or_else(|| v["message"].as_str())
        .unwrap_or("The request failed.");
    let code = e["code"].as_u64().or_else(|| e["status"].as_u64());
    let kind = e["type"].as_str().or_else(|| e["status"].as_str()).unwrap_or_default();
    let hint = match (code, kind) {
        (Some(401), _) | (_, "authentication_error" | "UNAUTHENTICATED") => " Check the key in the settings.",
        (Some(402), _) | (_, "billing_error") => " The account has no credit left.",
        (Some(429), _) | (_, "rate_limit_error" | "RESOURCE_EXHAUSTED") => " Too many requests: wait a moment.",
        (Some(529), _) | (_, "overloaded_error" | "UNAVAILABLE") => " The service is busy: try again soon.",
        _ if message.contains("API key") => " Check the key in the settings.",
        _ => "",
    };
    let message = message.trim();
    let stop = if hint.is_empty() || message.ends_with(['.', '!', '?']) {
        ""
    } else {
        "."
    };
    format!("{message}{stop}{hint}")
}

/// The body curl reads after its options: the whole configuration on its input, so the
/// key and the question appear on no command line.
fn config(r: &Request, body: &str) -> String {
    let quote = |s: &str| {
        let mut o = String::with_capacity(s.len() + 2);
        o.push('"');
        for ch in s.chars() {
            match ch {
                '"' => o.push_str("\\\""),
                '\\' => o.push_str("\\\\"),
                '\n' => o.push_str("\\n"),
                '\r' => o.push_str("\\r"),
                '\t' => o.push_str("\\t"),
                c => o.push(c),
            }
        }
        o.push('"');
        o
    };
    let mut c = format!("url = {}\n", quote(&r.url));
    for h in &r.headers {
        c.push_str(&format!("header = {}\n", quote(h)));
    }
    if !body.is_empty() {
        c.push_str(&format!("data-binary = {}\n", quote(body)));
    }
    c
}

fn curl(env: &Env) -> Result<PathBuf, String> {
    env.find("curl")
        .ok_or_else(|| "curl is not on this computer: install it to use models over the internet.".into())
}

/// Runs curl with a configuration and gives `on` each line it prints. Cancel stops it.
fn run(env: &Env, config: &str, cancel: &Arc<AtomicBool>, on: &mut dyn FnMut(&str)) -> Result<(), String> {
    let program = curl(env)?;
    let args: Vec<OsString> = [
        "--silent",
        "--show-error",
        "--no-buffer",
        "--fail-with-body",
        "--connect-timeout",
        "20",
        // A silence of three minutes ends it.
        "--speed-limit",
        "1",
        "--speed-time",
        "180",
        "--config",
        "-",
    ]
    .iter()
    .map(OsString::from)
    .collect();
    let mut child = daedalus_platform::process::piped(&program, &args)?;
    let (Some(mut stdin), Some(stdout), Some(mut stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        return Err("curl did not start.".into());
    };
    let input = config.to_string();
    let writer = std::thread::spawn(move || {
        stdin.write_all(input.as_bytes()).ok();
    });
    let words = std::thread::spawn(move || {
        let mut s = String::new();
        stderr.read_to_string(&mut s).ok();
        s
    });
    let id = child.id();
    let done = Arc::new(AtomicBool::new(false));
    let watcher = {
        let (cancel, done) = (cancel.clone(), done.clone());
        std::thread::spawn(move || {
            while !done.load(Ordering::Relaxed) {
                if cancel.load(Ordering::Relaxed) {
                    daedalus_platform::process::kill_tree(id);
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        })
    };
    // Bytes up to each end of line: a letter cut between two reads stays whole.
    let mut reader = BufReader::new(stdout);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) => on(&String::from_utf8_lossy(&buf)),
        }
    }
    let status = child.wait().map_err(|e| e.to_string());
    done.store(true, Ordering::Relaxed);
    writer.join().ok();
    watcher.join().ok();
    let said = words.join().unwrap_or_default();
    if cancel.load(Ordering::Relaxed) {
        return Err(CANCELLED.into());
    }
    match status?.code() {
        Some(0) => Ok(()),
        // The HTTP error's body was printed already, and read as an error.
        Some(22) => Err(String::new()),
        Some(6) => Err("The service's address was not found: check the connection.".into()),
        Some(7) => Err("The service could not be reached: check the connection.".into()),
        Some(28) => Err("The service took too long to answer.".into()),
        _ => Err(said.trim().trim_start_matches("curl: ").to_string()),
    }
}

/// Asks, and gives `on` each piece of the answer. Blocks: run it off the UI thread.
/// The end says why the answer stopped early, when it did.
#[allow(clippy::too_many_arguments)]
pub fn stream(
    env: &Env,
    p: Provider,
    key: &str,
    model: &str,
    messages: &[Message],
    most: usize,
    cancel: &Arc<AtomicBool>,
    on: &mut dyn FnMut(String),
) -> Result<Option<String>, String> {
    stream_from(env, p, p.base(), key, model, messages, most, cancel, on)
}

#[allow(clippy::too_many_arguments)]
fn stream_from(
    env: &Env,
    p: Provider,
    base: &str,
    key: &str,
    model: &str,
    messages: &[Message],
    most: usize,
    cancel: &Arc<AtomicBool>,
    on: &mut dyn FnMut(String),
) -> Result<Option<String>, String> {
    if model.trim().is_empty() {
        return Err(format!("Choose a model of {} in the settings.", p.name()));
    }
    let r = request(p, base, key, model.trim(), messages, most);
    let body = serde_json::to_string(&r.body).map_err(|e| e.to_string())?;
    let mut kind = String::new();
    let mut error: Option<String> = None;
    let mut end: Option<Option<String>> = None;
    let mut any = false;
    // An error answer may come over several lines: kept whole and read at the end.
    let mut rest = String::new();
    let ran = run(env, &config(&r, &body), cancel, &mut |l| {
        if !l.trim_start().starts_with("data:") && !l.trim_start().starts_with("event:") {
            rest.push_str(l);
        }
        for e in line(p, &mut kind, l) {
            match e {
                Event::Text(t) => {
                    any = true;
                    on(t);
                }
                // The reason it ended early stays: a last "stop" comes after it.
                Event::End(why) => {
                    if !matches!(end, Some(Some(_))) {
                        end = Some(why);
                    }
                }
                Event::Error(e) => error = Some(e),
            }
        }
    });
    if error.is_none()
        && let Ok(v) = serde_json::from_str::<Value>(rest.trim())
        && v.get("error").is_some()
    {
        error = Some(error_text(&v));
    }
    if let Some(e) = error {
        return Err(e);
    }
    match ran {
        Err(e) if e.is_empty() => Err(format!("{} refused the request.", p.name())),
        Err(e) => Err(e),
        Ok(()) => match end {
            Some(why) => Ok(why),
            None if any => Ok(Some("The answer stopped before its end.".into())),
            None => Err(format!("{} sent no answer.", p.name())),
        },
    }
}

/// The models a key can use, for the settings: (id, name), by name.
pub fn models(env: &Env, p: Provider, key: &str) -> Result<Vec<(String, String)>, String> {
    models_from(env, p, p.base(), key)
}

fn models_from(env: &Env, p: Provider, base: &str, key: &str) -> Result<Vec<(String, String)>, String> {
    let r = match p {
        Provider::OpenRouter => Request {
            url: format!("{base}/models"),
            headers: vec![format!("Authorization: Bearer {key}")],
            body: Value::Null,
        },
        Provider::Anthropic => Request {
            url: format!("{base}/models?limit=1000"),
            headers: vec![
                format!("x-api-key: {key}"),
                format!("anthropic-version: {ANTHROPIC_VERSION}"),
            ],
            body: Value::Null,
        },
        Provider::Google => Request {
            url: format!("{base}/models?pageSize=1000"),
            headers: vec![format!("x-goog-api-key: {key}")],
            body: Value::Null,
        },
    };
    let mut text = String::new();
    let ran = run(env, &config(&r, ""), &Arc::new(AtomicBool::new(false)), &mut |l| {
        text.push_str(l)
    });
    let v: Value = serde_json::from_str(&text).map_err(|_| match &ran {
        Err(e) if !e.is_empty() => e.clone(),
        _ => format!("{} sent an answer that was not understood.", p.name()),
    })?;
    if v.get("error").is_some() {
        return Err(error_text(&v));
    }
    ran.map_err(|e| {
        if e.is_empty() {
            format!("{} refused the request.", p.name())
        } else {
            e
        }
    })?;
    Ok(model_list(p, &v))
}

/// The models in an answer of a company's list of models.
pub fn model_list(p: Provider, v: &Value) -> Vec<(String, String)> {
    let empty = Vec::new();
    let mut out: Vec<(String, String)> = match p {
        Provider::OpenRouter | Provider::Anthropic => v["data"]
            .as_array()
            .unwrap_or(&empty)
            .iter()
            .filter_map(|m| {
                let id = m["id"].as_str()?;
                let name = m["name"].as_str().or_else(|| m["display_name"].as_str()).unwrap_or(id);
                Some((id.to_string(), name.to_string()))
            })
            .collect(),
        Provider::Google => v["models"]
            .as_array()
            .unwrap_or(&empty)
            .iter()
            .filter(|m| {
                m["supportedGenerationMethods"]
                    .as_array()
                    .is_some_and(|all| all.iter().any(|x| x == "generateContent"))
            })
            .filter_map(|m| {
                let id = m["name"].as_str()?.trim_start_matches("models/");
                let name = m["displayName"].as_str().unwrap_or(id);
                Some((id.to_string(), name.to_string()))
            })
            .collect(),
    };
    out.sort_by_key(|m| m.1.to_lowercase());
    out.dedup_by(|a, b| a.0 == b.0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conversation() -> Vec<Message> {
        vec![
            Message::new("system", "Be brief."),
            Message::new("assistant", "left out: no question before it"),
            Message::new("user", "What is 2+2?"),
            Message::new("assistant", ""),
            Message::new("user", "Say it in words."),
        ]
    }

    #[test]
    fn each_company_gets_the_question_in_its_own_form() {
        let m = conversation();
        let o = request(Provider::OpenRouter, "B", "K", "x/y", &m, 100);
        assert_eq!(o.url, "B/chat/completions");
        assert!(o.headers.contains(&"Authorization: Bearer K".to_string()));
        assert_eq!(o.body["messages"][0]["role"], "system");
        assert_eq!(o.body["messages"].as_array().map(Vec::len), Some(2));
        assert_eq!(o.body["messages"][1]["content"], "What is 2+2?\n\nSay it in words.");
        assert!(o.body.get("temperature").is_none());

        let a = request(Provider::Anthropic, "B", "K", "claude-opus-5-6", &m, 100);
        assert_eq!(a.url, "B/messages");
        assert_eq!(a.body["system"], "Be brief.");
        assert_eq!(a.body["messages"][0]["role"], "user");
        assert_eq!(a.body["max_tokens"], 100);
        assert_eq!(a.body["fallbacks"], "default");
        assert!(
            a.headers
                .iter()
                .any(|h| h == "anthropic-beta: server-side-fallback-2026-07-01")
        );
        let haiku = request(Provider::Anthropic, "B", "K", "claude-haiku-5-5", &m, 100);
        assert!(haiku.body.get("fallbacks").is_none());
        assert!(!haiku.headers.iter().any(|h| h.starts_with("anthropic-beta")));

        let g = request(Provider::Google, "B", "K", "models/gemini-x", &m, 100);
        assert_eq!(g.url, "B/models/gemini-x:streamGenerateContent?alt=sse");
        assert_eq!(g.body["systemInstruction"]["parts"][0]["text"], "Be brief.");
        assert_eq!(g.body["contents"][0]["role"], "user");
        let two = vec![
            Message::new("user", "a"),
            Message::new("assistant", "b"),
            Message::new("user", "c"),
        ];
        let g = request(Provider::Google, "B", "K", "g", &two, 100);
        assert_eq!(g.body["contents"][1]["role"], "model");
    }

    fn read(p: Provider, text: &str) -> Vec<Event> {
        let mut kind = String::new();
        text.lines().flat_map(|l| line(p, &mut kind, l)).collect()
    }

    #[test]
    fn openrouter_answers_are_read() {
        let s = ": OPENROUTER PROCESSING\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"Fo\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"ur\"},\"finish_reason\":\"stop\"}]}\n\ndata: {\"choices\":[],\"usage\":{\"total_tokens\":9}}\n\ndata: [DONE]\n";
        assert_eq!(
            read(Provider::OpenRouter, s),
            vec![Event::Text("Fo".into()), Event::Text("ur".into()), Event::End(None)]
        );
        let cut = "data: {\"choices\":[{\"delta\":{\"content\":\"a\"},\"finish_reason\":\"length\"}]}";
        assert_eq!(read(Provider::OpenRouter, cut)[1], Event::End(Some(LONG.into())));
        let err = "data: {\"error\":{\"code\":429,\"message\":\"Slow down\"}}";
        assert!(
            matches!(&read(Provider::OpenRouter, err)[0], Event::Error(e) if e.starts_with("Slow down") && e.contains("wait"))
        );
    }

    #[test]
    fn anthropic_answers_are_read() {
        let s = "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{}}\n\nevent: ping\ndata: {\"type\":\"ping\"}\n\nevent: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\"}}\n\nevent: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"\"}}\n\nevent: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"text_delta\",\"text\":\"Four\"}}\n\nevent: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"}}\n\nevent: message_stop\ndata: {\"type\":\"message_stop\"}\n";
        assert_eq!(
            read(Provider::Anthropic, s),
            vec![Event::Text("Four".into()), Event::End(None)]
        );
        let refused =
            "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"refusal\"}}";
        assert_eq!(
            read(Provider::Anthropic, refused),
            vec![Event::End(Some(DECLINED.into()))]
        );
        let err = "event: error\ndata: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"Overloaded\"}}";
        assert!(matches!(&read(Provider::Anthropic, err)[0], Event::Error(e) if e.contains("busy")));
        let whole =
            "{\"type\":\"error\",\"error\":{\"type\":\"authentication_error\",\"message\":\"invalid x-api-key\"}}";
        assert!(matches!(&read(Provider::Anthropic, whole)[0], Event::Error(e) if e.contains("Check the key")));
    }

    #[test]
    fn gemini_answers_are_read() {
        let s = "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"plan\",\"thought\":true},{\"text\":\"Fo\"}],\"role\":\"model\"}}]}\r\n\r\ndata: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"ur\"}]},\"finishReason\":\"STOP\"}]}\r\n";
        assert_eq!(
            read(Provider::Google, s),
            vec![Event::Text("Fo".into()), Event::Text("ur".into()), Event::End(None)]
        );
        let blocked = "data: {\"promptFeedback\":{\"blockReason\":\"SAFETY\"}}";
        assert!(matches!(&read(Provider::Google, blocked)[0], Event::End(Some(e)) if e.contains("safety")));
        let list = json!({"models": [
            {"name": "models/gemini-b", "displayName": "B", "supportedGenerationMethods": ["generateContent"]},
            {"name": "models/embed", "displayName": "E", "supportedGenerationMethods": ["embedContent"]},
            {"name": "models/gemini-a", "displayName": "A", "supportedGenerationMethods": ["generateContent", "countTokens"]}
        ]});
        assert_eq!(
            model_list(Provider::Google, &list),
            vec![
                ("gemini-a".to_string(), "A".to_string()),
                ("gemini-b".to_string(), "B".to_string())
            ]
        );
    }

    #[test]
    fn keys_are_kept_apart_and_readable_by_the_user_only() {
        let d = std::env::temp_dir().join(format!("daedalus-ai-keys-{}", std::process::id()));
        let mut env = Env::default();
        env.config.clone_from(&d);
        set_key(&env, Provider::Anthropic, " sk-ant-123456789 ").expect("saved");
        assert_eq!(
            key(&env, Provider::Anthropic),
            Some(("sk-ant-123456789".to_string(), KeyFrom::Settings))
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(keys_file(&env)).expect("file").permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        assert!(set_key(&env, Provider::Anthropic, "a\"b").is_err());
        set_key(&env, Provider::Anthropic, "").expect("removed");
        assert!(saved_keys(&env).get("anthropic").is_none());
        assert_eq!(masked("sk-or-v1-abcdefghijkl"), "sk-or-…ijkl");
        std::fs::remove_dir_all(&d).ok();
    }

    /// A server on this computer that answers once, as a company would; what it was
    /// sent comes back through the channel.
    fn serve(answer: &'static str) -> (String, std::sync::mpsc::Receiver<String>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let Ok((mut s, _)) = listener.accept() else { return };
            let mut r = BufReader::new(s.try_clone().expect("clone"));
            let mut head = String::new();
            let mut length = 0;
            loop {
                let mut l = String::new();
                if r.read_line(&mut l).unwrap_or(0) == 0 || l == "\r\n" {
                    break;
                }
                if let Some(n) = l.to_lowercase().strip_prefix("content-length:") {
                    length = n.trim().parse().unwrap_or(0);
                }
                head.push_str(&l);
            }
            let mut body = vec![0; length];
            r.read_exact(&mut body).ok();
            tx.send(format!("{head}\n{}", String::from_utf8_lossy(&body))).ok();
            s.write_all(answer.as_bytes()).ok();
        });
        (format!("http://127.0.0.1:{port}"), rx)
    }

    fn env_with_curl() -> Option<Env> {
        let mut env = Env::default();
        env.add_path(Env::shell_path(&std::env::temp_dir()));
        let found = env.find("curl").map(|_| env);
        assert!(
            found.is_some() || !std::path::Path::new("/usr/bin/curl").exists(),
            "curl is here but was not found"
        );
        found
    }

    /// The real services, with a key that is not one: each says so, in words.
    #[test]
    #[ignore = "reaches the internet"]
    fn the_real_services_refuse_a_made_up_key() {
        let Some(env) = env_with_curl() else { return };
        let m = vec![Message::new("user", "hi")];
        for (p, model) in [
            (Provider::OpenRouter, "openrouter/auto"),
            (Provider::Anthropic, "claude-haiku-5-5"),
            (Provider::Google, "gemini-2.5-flash"),
        ] {
            let r = stream(
                &env,
                p,
                "made-up-key-123",
                model,
                &m,
                10,
                &Arc::new(AtomicBool::new(false)),
                &mut |_| {},
            );
            eprintln!("{}: {r:?}", p.name());
            assert!(matches!(&r, Err(e) if !e.is_empty()), "{}: {r:?}", p.name());
            let l = models(&env, p, "made-up-key-123");
            eprintln!("{} models: {:?}", p.name(), l.as_ref().map(Vec::len));
        }
    }

    #[test]
    fn a_long_question_reaches_the_company_and_the_answer_comes_back() {
        let Some(env) = env_with_curl() else { return };
        let (base, sent) = serve(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\nevent: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"h\u{e9}llo\"}}\n\nevent: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
        );
        // More than a megabyte, with quotes, backslashes and line breaks in it.
        let code = "let s = \"a\\\\b\";\n".repeat(80_000);
        let m = vec![Message::new("user", code.clone())];
        let mut got = String::new();
        let r = stream_from(
            &env,
            Provider::Anthropic,
            &base,
            "sk-test-key",
            "claude-haiku-5-5",
            &m,
            10,
            &Arc::new(AtomicBool::new(false)),
            &mut |t| got.push_str(&t),
        );
        assert_eq!(r, Ok(None));
        assert_eq!(got, "héllo");
        let request = sent.recv().expect("sent");
        assert!(request.contains("x-api-key: sk-test-key"));
        let body: Value = serde_json::from_str(request.split_once("\n\n").expect("body").1.trim()).expect("json");
        assert_eq!(body["messages"][0]["content"].as_str(), Some(code.as_str()));
    }

    #[test]
    fn why_an_answer_ended_early_is_kept_to_the_end() {
        let Some(env) = env_with_curl() else { return };
        let m = vec![Message::new("user", "hi")];
        let (base, _) = serve(
            "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\nevent: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"a\"}}\n\nevent: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"max_tokens\"}}\n\nevent: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
        );
        let r = stream_from(
            &env,
            Provider::Anthropic,
            &base,
            "k",
            "claude-haiku-5-5",
            &m,
            10,
            &Arc::new(AtomicBool::new(false)),
            &mut |_| {},
        );
        assert_eq!(r, Ok(Some(LONG.to_string())));
        let (base, _) = serve(
            "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"a\"},\"finish_reason\":\"length\"}]}\n\ndata: [DONE]\n\n",
        );
        let r = stream_from(
            &env,
            Provider::OpenRouter,
            &base,
            "k",
            "m",
            &m,
            10,
            &Arc::new(AtomicBool::new(false)),
            &mut |_| {},
        );
        assert_eq!(r, Ok(Some(LONG.to_string())));
    }

    #[test]
    fn stop_ends_an_answer_that_is_still_coming() {
        let Some(env) = env_with_curl() else { return };
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let base = format!("http://127.0.0.1:{}", listener.local_addr().expect("addr").port());
        std::thread::spawn(move || {
            let Ok((mut s, _)) = listener.accept() else { return };
            s.write_all(b"HTTP/1.1 200 OK\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"a\"}}]}\n\n")
                .ok();
            // Held open, as a long answer would be.
            std::thread::sleep(std::time::Duration::from_secs(30));
        });
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let begun = std::time::Instant::now();
        let m = vec![Message::new("user", "hi")];
        let r = stream_from(
            &env,
            Provider::OpenRouter,
            &base,
            "k",
            "m",
            &m,
            10,
            &cancel,
            &mut |_| {
                stop.store(true, Ordering::Relaxed);
            },
        );
        assert_eq!(r, Err(CANCELLED.to_string()));
        assert!(
            begun.elapsed() < std::time::Duration::from_secs(3),
            "{:?}",
            begun.elapsed()
        );
    }

    #[test]
    fn an_error_of_the_company_is_said() {
        let Some(env) = env_with_curl() else { return };
        let (base, _) = serve(
            "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{\"type\":\"error\",\"error\":{\"type\":\"authentication_error\",\"message\":\"invalid x-api-key\"}}",
        );
        let m = vec![Message::new("user", "hi")];
        let r = stream_from(
            &env,
            Provider::Anthropic,
            &base,
            "bad",
            "claude-haiku-5-5",
            &m,
            10,
            &Arc::new(AtomicBool::new(false)),
            &mut |_| {},
        );
        assert_eq!(r, Err("invalid x-api-key. Check the key in the settings.".to_string()));
    }
}
