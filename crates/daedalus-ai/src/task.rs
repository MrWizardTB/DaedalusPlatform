//! What the IDE asks of Daedalus AI, and how the answers are cleaned. The language's
//! name comes from the file being edited; nothing here knows any language.

use serde::{Deserialize, Serialize};

/// The longest code the model reads: longer is cut, so an answer stays quick.
const MOST_CODE: usize = 1600;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Task {
    /// One sentence that says what the code does, for a comment above it.
    Comment { language: String, code: String },
    /// The code a comment describes.
    Code { language: String, comment: String },
}

impl Task {
    /// The question, as the model takes it best (tried on the model).
    pub fn ask(&self) -> String {
        match self {
            Task::Comment { language, code } => format!(
                "Describe what this {language} code does in one short sentence, as a code comment.\n\n{}",
                cut(code)
            ),
            // "The function only" keeps it from adding an example of its use (tried).
            Task::Code { language, comment } => format!(
                "Write a {language} function that does what this comment says. Answer with the function only, \
                 no example and no explanation.\n\n{}",
                cut(comment)
            ),
        }
    }

    /// The question as a conversation: what the model is, then the question.
    pub fn messages(&self) -> Vec<crate::server::Message> {
        vec![
            crate::server::Message::new("system", "You are a helpful coding assistant."),
            crate::server::Message::new("user", self.ask()),
        ]
    }

    /// How long the answer may be, in tokens.
    pub fn most(&self) -> usize {
        match self {
            Task::Comment { .. } => 48,
            Task::Code { .. } => 160,
        }
    }

    /// The answer, as the IDE puts it in the file: a sentence without quotes or
    /// comment signs, or code without fences and talk.
    pub fn clean(&self, answer: &str) -> String {
        match self {
            Task::Comment { .. } => sentence(answer),
            Task::Code { comment, .. } => code(answer, comment),
        }
    }
}

fn cut(text: &str) -> &str {
    match text.char_indices().nth(MOST_CODE) {
        Some((i, _)) => &text[..i],
        None => text,
    }
}

/// The first sentence, without comment signs, quotes or a code fence around it.
pub fn sentence(answer: &str) -> String {
    let line = answer
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with("```"))
        .unwrap_or_default();
    let mut s = line
        .trim_start_matches(|c: char| "/#*-;!<>".contains(c) || c.is_whitespace())
        .trim_end_matches("*/")
        .trim_end_matches("-->")
        .trim()
        .trim_matches(|c| c == '"' || c == '`' || c == '\'')
        .trim()
        .to_string();
    // One sentence: the model sometimes goes on with a second.
    if let Some(i) = s.find(". ") {
        s.truncate(i + 1);
    }
    without_subject(&s)
}

/// "This JavaScript function calculates the total." becomes "Calculates the total.",
/// as comments are written.
fn without_subject(s: &str) -> String {
    let lower = s.to_lowercase();
    if !lower.starts_with("this ") {
        return s.to_string();
    }
    let nouns = [
        "function",
        "method",
        "code",
        "snippet",
        "class",
        "component",
        "rule",
        "query",
        "script",
        "block",
    ];
    let words: Vec<&str> = s.split(' ').collect();
    // The subject ends at its noun, within the first few words.
    let Some(at) = words
        .iter()
        .take(5)
        .position(|w| nouns.contains(&w.to_lowercase().trim_end_matches(',')))
    else {
        return s.to_string();
    };
    let rest = words[at + 1..].join(" ");
    // "This code is …" says what it is, not what it does: kept whole.
    if ["is ", "are ", "was ", "has "].iter().any(|v| rest.starts_with(v)) {
        return s.to_string();
    }
    let mut c = rest.chars();
    match c.next() {
        Some(f) if f.is_lowercase() => f.to_uppercase().chain(c).collect(),
        _ => s.to_string(),
    }
}

/// The code of an answer: inside its fence if it has one, without the comment it was
/// asked for when the model repeats it, at most 30 lines.
pub fn code(answer: &str, comment: &str) -> String {
    let inner = match answer.find("```") {
        Some(start) => {
            let after = &answer[start + 3..];
            // The fence's first line names the language.
            let body = after.split_once('\n').map_or("", |(_, b)| b);
            body.split("```").next().unwrap_or(body)
        }
        None => answer,
    };
    let asked = comment.trim();
    let lines: Vec<&str> = inner
        .lines()
        .skip_while(|l| l.trim().is_empty() || l.trim() == asked)
        .take(30)
        .collect();
    lines.join("\n").trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_cleaned_as_the_model_gives_them() {
        // Answers the model gave, from the trial.
        assert_eq!(
            sentence(
                "This function calculates the total price of items by summing up the prices and quantities of each item in the input array."
            ),
            "Calculates the total price of items by summing up the prices and quantities of each item in the input array."
        );
        assert_eq!(
            sentence("\"This function calculates the total. It returns 0 for none.\""),
            "Calculates the total."
        );
        assert_eq!(sentence("// Returns the user."), "Returns the user.");
        assert_eq!(
            sentence(
                "This JavaScript function fetches a user's information from the API and returns it as a JSON object."
            ),
            "Fetches a user's information from the API and returns it as a JSON object."
        );
        assert_eq!(sentence("This code is fine."), "This code is fine.");
        assert_eq!(sentence("This one adds two numbers."), "This one adds two numbers.");
        assert_eq!(sentence("```\n# Makes a slug\n```"), "Makes a slug");
        let answer = "```javascript\n// Returns the initials\nfunction initials(name) {\n  return name;\n}\n```";
        assert_eq!(
            code(answer, "// Returns the initials"),
            "function initials(name) {\n  return name;\n}"
        );
        assert_eq!(code("function a() {}\n", "// a"), "function a() {}");
        let long = "x".repeat(5000);
        let ask = Task::Comment {
            language: "Go".into(),
            code: long,
        }
        .ask();
        assert!(ask.len() < 1800);
        assert!(ask.contains("this Go code"));
    }
}
