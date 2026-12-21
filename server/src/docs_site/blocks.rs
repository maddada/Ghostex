//! A section's parts as the Docs window draws them: plain Markdown, numbered steps and
//! callout boxes.
//!
//! The site writes steps with its `<Steps>` component, which `llms-full.txt` flattens to
//! `1. **Title**` lines with the step's words indented under them, and callouts as
//! `:::tip[Title]` … `:::`. A section's `text` keeps the flat words for search, `ghostex docs
//! read` and the guide file; these parts are only for drawing.
//!
//! CDXC:GhostexDocs 2026-12-21 WHY: The Docs window draws steps and tip boxes the way
//! ghostex.dev does (look B, the user's pick on Q2218), so gxserver hands it the parts instead of
//! each client re-reading the site's export format.
//! SEE-ALSO: apps/desktop/src/app/window/docs_window/model.rs (reads `blocks`),
//! apps/desktop/src/app/window/docs_window/page.rs (draws them).

use serde_json::{json, Value};

pub(crate) enum Block {
    Markdown(String),
    Steps(Vec<Step>),
    Callout {
        /// `tip`, `note`, `warning`, `caution` or `danger`, as the site writes it.
        tone: String,
        title: String,
        text: String,
    },
}

pub(crate) struct Step {
    pub title: String,
    pub text: String,
}

impl Block {
    pub fn to_json(&self) -> Value {
        match self {
            Block::Markdown(text) => json!({"kind": "markdown", "text": text}),
            Block::Steps(steps) => json!({
                "kind": "steps",
                "steps": steps
                    .iter()
                    .map(|step| json!({"title": step.title, "text": step.text}))
                    .collect::<Vec<_>>(),
            }),
            Block::Callout { tone, title, text } => {
                json!({"kind": "callout", "tone": tone, "title": title, "text": text})
            }
        }
    }
}

/// The title of a step line, `1. **Open Send Bug**`: a number and a wholly bold line, not
/// indented. A list item with words after its bold part (`1. **Look**: …`) is an ordinary list.
fn step_title(line: &str) -> Option<&str> {
    let (number, rest) = line.split_once(". ")?;
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let title = rest.trim_end().strip_prefix("**")?.strip_suffix("**")?;
    (!title.is_empty() && !title.contains("**")).then_some(title)
}

/// A line inside a step: blank, or indented under the step's title (up to four spaces or one
/// tab come off).
fn step_line(line: &str) -> Option<&str> {
    if line.trim().is_empty() {
        return Some("");
    }
    if let Some(rest) = line.strip_prefix('\t') {
        return Some(rest);
    }
    let spaces = line.len() - line.trim_start_matches(' ').len();
    (spaces > 0).then(|| &line[spaces.min(4)..])
}

/// `:::tip[Title]` or `:::note`: the tone and the title (empty when there is none).
fn callout_open(line: &str) -> Option<(String, String)> {
    let rest = line.trim().strip_prefix(":::")?;
    if rest.is_empty() {
        return None;
    }
    let (tone, title) = match rest.split_once('[') {
        Some((tone, title)) => (tone, title.strip_suffix(']').unwrap_or(title)),
        None => (rest, ""),
    };
    Some((tone.trim().to_ascii_lowercase(), title.trim().to_string()))
}

/// Splits a section's lines (its words, with callouts still marked) into parts.
pub(crate) fn blocks(lines: &[String], tidy: fn(&[String]) -> String) -> Vec<Block> {
    let mut out = Vec::new();
    let mut plain: Vec<String> = Vec::new();
    let mut index = 0;
    let flush = |plain: &mut Vec<String>, out: &mut Vec<Block>| {
        let text = tidy(plain);
        if !text.is_empty() {
            out.push(Block::Markdown(text));
        }
        plain.clear();
    };
    while index < lines.len() {
        let line = lines[index].as_str();
        if line.trim_start().starts_with("```") {
            // A code block is copied whole, so a `1. **x**` or `:::` inside it stays code.
            plain.push(line.to_string());
            index += 1;
            while index < lines.len() {
                plain.push(lines[index].clone());
                index += 1;
                if lines[index - 1].trim_start().starts_with("```") {
                    break;
                }
            }
            continue;
        }
        if let Some((tone, title)) = callout_open(line) {
            flush(&mut plain, &mut out);
            let mut body = Vec::new();
            index += 1;
            while index < lines.len() && lines[index].trim() != ":::" {
                body.push(lines[index].clone());
                index += 1;
            }
            index += 1;
            out.push(Block::Callout {
                tone,
                title,
                text: tidy(&body),
            });
            continue;
        }
        if step_title(line).is_some() {
            flush(&mut plain, &mut out);
            let mut steps = Vec::new();
            while let Some(title) = lines.get(index).and_then(|line| step_title(line)) {
                let mut body = Vec::new();
                index += 1;
                let mut fence = false;
                while let Some(line) = lines.get(index) {
                    let inner = if fence {
                        Some(step_line(line).unwrap_or(line.as_str()))
                    } else {
                        step_line(line)
                    };
                    let Some(inner) = inner else { break };
                    if inner.trim_start().starts_with("```") {
                        fence = !fence;
                    }
                    body.push(inner.to_string());
                    index += 1;
                }
                steps.push(Step {
                    title: title.to_string(),
                    text: tidy(&body),
                });
            }
            out.push(Block::Steps(steps));
            continue;
        }
        plain.push(line.to_string());
        index += 1;
    }
    flush(&mut plain, &mut out);
    out
}
