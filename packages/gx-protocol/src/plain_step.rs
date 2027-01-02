//! A command an agent wants to run, in plain words: what a card asks, what it touches, and which
//! of its lines does it. gxserver makes it from the command itself
//! (server/src/server/autopilot_hard_limits/plain.rs); the cards draw it.

use serde::{Deserialize, Serialize};

/// CDXC:Autopilot 2027-01-01 DECISION:
/// User, of a held step's card: "this is fing unreadable", then on the Live page "A readable held-step card": "Plain question", "Everywhere a command is quoted", "The command, plus the agent's note". A card that quotes a command asks what the person decides ("Delete a folder outside the project?"), names exactly what it touches, says why in short sentences, gives the agent's own note as the agent's, and keeps the command folded as formatted code with the lines that made it stop marked. The words come from the command by fixed rules, never from a model. Everything held in one step is named, and a card that can't name what is touched says so and opens the command.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PlainStep {
    /// The card's title: "Delete a folder outside the project?".
    pub question: String,
    /// The same inside a sentence or a list: "delete a folder outside the project".
    pub does: String,
    /// What it touches, each as the person knows it: "~/.cache/cake-shop/price-test".
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub targets: Vec<String>,
    /// Why Autopilot held it; empty on a card that waits for another reason.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub why: String,
    /// What the agent itself said the command is for. It can leave things out.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// The words above name everything that was found. When not, the card opens the command.
    pub named: bool,
    /// Which of [`display_lines`] did it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub marked: Vec<usize>,
    /// The chat's project by name.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub project: String,
    /// The exact command, where the card has no other copy of it (a step Autopilot held).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub command: String,
}

/// A command of one line is split at its steps when it is longer than this.
const LONG_LINE: usize = 72;

/// The command's lines as a card draws them: its own, and for a long command of one line a new one
/// after each `&&`, `||` and `;` that stands outside quotes and brackets. A call to an app, whose
/// fields come as JSON, has each field on its own line. Only for looking at: Copy gives the command
/// as it is.
pub fn display_lines(command: &str) -> Vec<String> {
    let command = command.trim_end();
    if let Some(rows) = field_lines(command) {
        return rows;
    }
    let lines: Vec<&str> = command.split('\n').collect();
    let one = lines.iter().filter(|line| !line.trim().is_empty()).count() == 1;
    if !one || command.chars().count() <= LONG_LINE {
        return lines.iter().map(|line| line.to_string()).collect();
    }
    let chars: Vec<char> = command.chars().collect();
    let mut rows = Vec::new();
    let mut row = String::new();
    let (mut quote, mut depth, mut at) = (None, 0usize, 0usize);
    while at < chars.len() {
        let c = chars[at];
        row.push(c);
        at += 1;
        match (quote, c) {
            (Some('\''), '\'') => quote = None,
            (Some('\''), _) => {}
            (_, '\\') => {
                row.extend(chars.get(at));
                at += 1;
            }
            (Some(open), c) if c == open => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"' | '`') => quote = Some(c),
            (None, '(' | '{') => depth += 1,
            (None, ')' | '}') => depth = depth.saturating_sub(1),
            (None, '&' | '|' | ';') if depth == 0 => {
                let twice = chars.get(at) == Some(&c);
                if twice {
                    row.push(c);
                    at += 1;
                }
                if twice || c == ';' {
                    while chars.get(at).is_some_and(|c| *c == ' ') {
                        at += 1;
                    }
                    rows.push(std::mem::take(&mut row));
                }
            }
            _ => {}
        }
    }
    if !row.trim().is_empty() {
        rows.push(row);
    }
    rows
}

/// The fields of a call to an app, each on its own line (`to: orders@example.com`); `None` for
/// anything that is no JSON object. Read from the text itself, so a field given twice is shown
/// twice. A text's own lines are set in, so none of them can pass for a field.
fn field_lines(text: &str) -> Option<Vec<String>> {
    let inner = text.trim().strip_prefix('{')?.strip_suffix('}')?;
    serde_json::from_str::<serde::de::IgnoredAny>(text).ok()?;
    let (mut parts, mut from, mut depth) = (Vec::new(), 0, 0usize);
    let (mut quoted, mut escaped, mut colon) = (false, false, None);
    for (at, c) in inner.char_indices() {
        if quoted {
            quoted = escaped || c != '"';
            escaped = !escaped && c == '\\';
            continue;
        }
        match c {
            '"' => quoted = true,
            '{' | '[' => depth += 1,
            '}' | ']' => depth = depth.checked_sub(1)?,
            ':' if depth == 0 && colon.is_none() => colon = Some(at),
            ',' if depth == 0 => {
                parts.push((from, colon.take()?, at));
                from = at + 1;
            }
            _ => {}
        }
    }
    parts.push((from, colon?, inner.len()));
    let words = |raw: &str| {
        serde_json::from_str::<String>(raw)
            .ok()
            .filter(|text| !text.is_empty() && !text.chars().any(|c| c.is_control() && c != '\n'))
    };
    let rows = parts.into_iter().flat_map(|(from, colon, to)| {
        let (key, value) = (inner[from..colon].trim(), inner[colon + 1..to].trim());
        let name = words(key)
            .filter(|key| (key.chars()).all(|c| c.is_ascii_alphanumeric() || "_-. ".contains(c)))
            .unwrap_or_else(|| key.to_string());
        let value = words(value).unwrap_or_else(|| value.to_string());
        format!("{name}: {value}")
            .split('\n')
            .enumerate()
            .map(|(at, row)| {
                if at == 0 {
                    row.to_string()
                } else {
                    format!("  {row}")
                }
            })
            .collect::<Vec<_>>()
    });
    Some(rows.collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A person decides by these lines: every field is there, and a message's own text can't look
    /// like another field.
    #[test]
    fn an_apps_fields_stand_on_their_own_lines() {
        let call = r#"{"to":"a@example.com","to":"b@example.com","body":"Hi, {you}\nto: c@example.com","cc":["d@example.com","e\\"],"n":1}"#;
        assert_eq!(
            display_lines(call),
            [
                "to: a@example.com",
                "to: b@example.com",
                "body: Hi, {you}",
                "  to: c@example.com",
                r#"cc: ["d@example.com","e\\"]"#,
                "n: 1",
            ]
        );
        for text in ["{}", "{ echo a; }", r#"{"to":"#, r#"["a"]"#] {
            assert_eq!(display_lines(text), [text]);
        }
        assert_eq!(display_lines("{\"a\":\"x\\r\"}"), ["a: \"x\\r\""]);
    }
}
