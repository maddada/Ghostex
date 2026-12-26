//! Whether an MCP or connector tool call asks for what only a person does (a sign-in, an OAuth or
//! connection setup, an identity check, or a payment), and stripping free-text prose fields from
//! its JSON arguments before hard-limit checks run.
//!
//! CDXC:Autopilot 2026-12-05 DECISION:
//! User, after Autopilot declined posting the 12.10.1 Discord release announcement through `DISCORDBOT_CREATE_MESSAGE` because its body said "holds the port after login": "fix auto pilot blocking u from sending pls i think its wrong". Free-text values inside an MCP or connector call's JSON arguments (`content`, `body`, `text`, `title`, `description` and similar prose fields) are not searched for `NEVER` sign-in/identity/payment words, `POSTS` public-posting words, or shell/git/GitHub hard-limit phrases (`written_limits`, `word_limits`, `named_limits`). The tool's name, slugs, actions, URLs, non-prose values and every argument key are still checked (so a sign-in, OAuth/connection setup, payment or checkout tool stays `Never`, merge/release slugs still hit their limits, and Discord/Slack/email/X tools still hit `Limit::PostPublicly`), and shell commands are unchanged.
//!
//! SEE-ALSO: server/src/server/autopilot_hard_limits/asked.rs (`asked`, `NEVER`), server/src/server/autopilot_command_phrases.rs (`PERSON_WORDS`, `parts`), server/src/connectors/agent/calls.rs (`card_question`, `card_input`).

use std::borrow::Cow;

use serde_json::Value;

use super::asked::names_person_step;
use crate::server::autopilot_command_phrases::{parts, PERSON_WORDS};

/// The note `connectors/agent/calls.rs` (`card_input`) appends after a pretty-printed JSON block
/// when long values were shortened.
const SHORTENED_INPUT_NOTE: &str = "\n(Long values are shortened here; the call sends them whole.)";

/// How the card of an Executor program starts (`connectors/agent/calls.rs`, `program_question`).
const PROGRAM_CARD: &str = "Allow this agent to run a program through Executor? It can use ";

/// Extra word phrases that mark an MCP/connector tool or slug as OAuth or connection setup.
const CONNECTOR_NEVER_WORDS: [&[&str]; 10] = [
    &["oauth"],
    &["initiate", "connection"],
    &["create", "connection"],
    &["manage", "connection"],
    &["add", "connection"],
    &["setup", "connection"],
    &["authorize", "connection"],
    &["connect", "account"],
    &["link", "account"],
    &["auth", "config"],
];

/// Argument keys (normalized to lowercase snake_case) whose string values are free text sent to a
/// channel, email, issue, document or similar destination rather than an action or endpoint.
const FREE_TEXT_KEYS: &[&str] = &[
    "content",
    "body",
    "text",
    "title",
    "description",
    "subject",
    "message",
    "msg",
    "comment",
    "summary",
    "note",
    "notes",
    "memo",
    "markdown",
    "md",
    "mrkdwn",
    "html",
    "plaintext",
    "richtext",
    "caption",
    "snippet",
    "reply",
    "bio",
    "announcement",
    "excerpt",
    "details",
    "footer",
    "heading",
    "headline",
    "subtitle",
    "tagline",
    "blurb",
    "quote",
    "transcript",
    "feedback",
    "reason",
    "explanation",
    "rationale",
    "changelog",
    "paragraph",
    "draft",
    "alt",
    "prompt",
    "tweet",
    "instructions",
];

/// Suffixes of normalized argument keys whose string values are free text (`issue_body`,
/// `html_body`, `email_subject`, `release_notes`, `message_content`, etc.).
const FREE_TEXT_SUFFIXES: &[&str] = &[
    "_content",
    "_body",
    "_text",
    "_title",
    "_description",
    "_subject",
    "_message",
    "_comment",
    "_summary",
    "_note",
    "_notes",
    "_markdown",
    "_html",
    "_caption",
    "_snippet",
    "_reply",
];

/// Keys whose nested objects represent display-text blocks (Discord `embeds`, Slack `blocks` and
/// `attachments`, Notion `rich_text`), where nested `name` and `value` fields are also free text.
const DISPLAY_CONTAINER_KEYS: &[&str] = &[
    "embeds",
    "embed",
    "blocks",
    "attachments",
    "rich_text",
    "richtext",
    "paragraphs",
    "sections",
];

/// Keys that may hold a JSON-encoded nested arguments object as a string.
const NESTED_ARGS_KEYS: &[&str] = &["arguments", "input", "params", "payload"];

/// Whether `tool` (already lowercased) is an MCP or Ghostex Connectors tool call.
pub(super) fn is_connector_or_mcp(tool: &str) -> bool {
    tool == "connector"
        || tool.starts_with("mcp")
        || tool.starts_with("composio_")
        || tool.starts_with("executor_")
}

/// Returns `raw_text` with free-text prose string values inside parsed JSON arguments blanked out
/// so hard-limit checks (`POSTS`, `written_limits`, `word_limits`, `named_limits`) do not trigger
/// on commands or service names quoted inside a Discord, Slack, email, issue or doc message body.
/// Tool names, slugs, actions, URLs, non-prose values, argument keys, non-JSON blocks (such as
/// Connectors card headers) and cut/invalid JSON stay intact; an Executor program keeps what
/// [`program_does`] gives.
pub(super) fn strip_free_text<'a>(tool: &str, raw_text: &'a str) -> Cow<'a, str> {
    if !is_connector_or_mcp(tool) {
        return Cow::Borrowed(raw_text);
    }
    if tool == "connector" {
        if let Some(does) = program_does(raw_text) {
            return Cow::Owned(does);
        }
        let mut changed = false;
        let blocks: Vec<Cow<'a, str>> = raw_text
            .split("\n\n")
            .map(|block| {
                let candidate = block
                    .trim()
                    .strip_suffix(SHORTENED_INPUT_NOTE)
                    .unwrap_or(block.trim());
                if let Some(mut value) = parse_json_container(candidate) {
                    if strip_value(&mut value, false) {
                        changed = true;
                        if let Ok(serialized) = serde_json::to_string(&value) {
                            return Cow::Owned(serialized);
                        }
                    }
                }
                Cow::Borrowed(block)
            })
            .collect();
        return if changed {
            Cow::Owned(blocks.join("\n\n"))
        } else {
            Cow::Borrowed(raw_text)
        };
    }
    let Some(mut value) = parse_json_container(raw_text) else {
        return Cow::Borrowed(raw_text);
    };
    if !strip_value(&mut value, false) {
        return Cow::Borrowed(raw_text);
    }
    serde_json::to_string(&value)
        .map(Cow::Owned)
        .unwrap_or(Cow::Borrowed(raw_text))
}

fn parse_json_container(text: &str) -> Option<Value> {
    let trimmed = text.trim();
    if !(trimmed.starts_with('{') || trimmed.starts_with('[')) {
        return None;
    }
    serde_json::from_str::<Value>(trimmed)
        .ok()
        .filter(|value| value.is_object() || value.is_array())
}

/// Blanks free-text string values inside `value`, returning whether anything changed.
fn strip_value(value: &mut Value, in_display_container: bool) -> bool {
    match value {
        Value::Object(map) => {
            let mut changed = false;
            for (key, val) in map.iter_mut() {
                let norm = normalize_key(key);
                if is_free_text_key(&norm, in_display_container) {
                    changed |= strip_free_text_value(val);
                    continue;
                }
                let child_display = in_display_container || is_display_container_key(&norm);
                if NESTED_ARGS_KEYS.contains(&norm.as_str()) {
                    if let Value::String(text) = val {
                        if let Some(mut parsed) = parse_json_container(text) {
                            if strip_value(&mut parsed, child_display) {
                                if let Ok(serialized) = serde_json::to_string(&parsed) {
                                    *text = serialized;
                                    changed = true;
                                }
                            }
                            continue;
                        }
                    }
                }
                changed |= strip_value(val, child_display);
            }
            changed
        }
        Value::Array(items) => {
            let mut changed = false;
            for item in items.iter_mut() {
                changed |= strip_value(item, in_display_container);
            }
            changed
        }
        Value::String(_) | Value::Null | Value::Bool(_) | Value::Number(_) => false,
    }
}

fn strip_free_text_value(value: &mut Value) -> bool {
    match value {
        Value::String(text) if !text.is_empty() => {
            text.clear();
            true
        }
        Value::Array(items) => {
            let mut changed = false;
            for item in items.iter_mut() {
                changed |= strip_free_text_value(item);
            }
            changed
        }
        Value::Object(_) => strip_value(value, true),
        Value::String(_) | Value::Null | Value::Bool(_) | Value::Number(_) => false,
    }
}

/// Whether this MCP or connector tool call asks for a sign-in, OAuth/connection setup, identity
/// check or payment, ignoring free-text string values inside parsed JSON arguments.
///
/// `tool` is lowercased; `raw_text` is the approval text as written (original case, so camelCase
/// names split cleanly). Non-JSON or truncated JSON falls back to searching the raw text whole.
pub(super) fn asks_never(tool: &str, raw_text: &str) -> bool {
    if tool == "connector" {
        return connector_card_asks_never(raw_text);
    }
    let parsed = parse_json_container(raw_text);
    let list_only_manage =
        is_manage_connections_name(tool) && parsed.as_ref().is_some_and(lists_connections_only);
    if !list_only_manage && text_asks_never(tool) {
        return true;
    }
    match parsed {
        Some(value) => value_asks_never(&value, false),
        None => text_asks_never(raw_text),
    }
}

/// Ghostex's Connectors approval card (`connectors/agent/calls.rs`): a header naming the tool(s)
/// followed by zero or more `\n\n`-separated pretty-printed JSON inputs, or an Executor program's
/// code (see [`program_does`]).
fn connector_card_asks_never(raw_text: &str) -> bool {
    if let Some(does) = program_does(raw_text) {
        return text_asks_never(&does);
    }
    for block in raw_text.split("\n\n") {
        let candidate = block
            .trim()
            .strip_suffix(SHORTENED_INPUT_NOTE)
            .unwrap_or(block.trim());
        if let Some(value) = parse_json_container(candidate) {
            if value_asks_never(&value, false) {
                return true;
            }
            continue;
        }
        if text_asks_never(block) {
            return true;
        }
    }
    false
}

/// What the card of an Executor program says it does: its first line, which names every tool it
/// can call, and the addresses its code holds. Where that line names an app's every tool, the names
/// in the code too, since one of them may be the tool. `None` for any other card.
///
/// CDXC:Autopilot 2026-12-26 DECISION:
/// User, after Autopilot refused a drawing twice because a made-up project in it said "Card payments are ready to try" ("i dont understand how copilot is blocking something.. usually it's there to allow stuff"), then "what u said above is good" to the Live page: what a step does counts, not the words in it. A program reaches nothing but the tools its card names (connectors/executor/paths.rs), so the texts and pictures its code carries are not searched for sign-in, payment, posting or git words.
fn program_does(raw_text: &str) -> Option<String> {
    let (header, code) = raw_text.split_once("\n\n")?;
    let reach = header.strip_prefix(PROGRAM_CARD)?;
    let mut does = header.to_string();
    let mut add = |text: &str| {
        does.push('\n');
        does.push_str(text);
    };
    let any_tool = reach.starts_with("any tool in ") || reach.contains(", any tool in ");
    let mut rest = code;
    while let Some(at) = rest.find(['"', '\'', '`']) {
        if any_tool {
            add(&rest[..at]);
        }
        let quote = rest.as_bytes()[at] as char;
        let inside = &rest[at + 1..];
        let end = string_end(inside, quote);
        let text = &inside[..end];
        let address = text.starts_with("http://") || text.starts_with("https://");
        if !text.contains(char::is_whitespace) && (address || (any_tool && !text.contains('<'))) {
            add(text);
        }
        rest = inside.get(end + 1..).unwrap_or_default();
    }
    if any_tool {
        add(rest);
    }
    Some(does)
}

/// Where the string ends that starts before `text`; its whole length when it is not closed.
fn string_end(text: &str, quote: char) -> usize {
    let mut escaped = false;
    for (at, c) in text.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            c if c == quote => return at,
            _ => {}
        }
    }
    text.len()
}

/// Walks a parsed JSON argument value, always checking every object key and every non-free-text
/// string value while skipping free-text prose strings.
fn value_asks_never(value: &Value, in_display_container: bool) -> bool {
    match value {
        Value::Object(map) => {
            let list_only_manage = map
                .get("tool_slug")
                .and_then(Value::as_str)
                .is_some_and(is_manage_connections_name)
                && map.get("arguments").is_some_and(lists_connections_only);
            for (key, val) in map {
                if text_asks_never(key) {
                    return true;
                }
                if list_only_manage && key == "tool_slug" {
                    continue;
                }
                let norm = normalize_key(key);
                if is_free_text_key(&norm, in_display_container) {
                    if free_text_value_asks_never(val) {
                        return true;
                    }
                    continue;
                }
                let child_display = in_display_container || is_display_container_key(&norm);
                if NESTED_ARGS_KEYS.contains(&norm.as_str()) {
                    if let Value::String(text) = val {
                        let trimmed = text.trim();
                        if trimmed.starts_with('{') || trimmed.starts_with('[') {
                            if let Ok(parsed) = serde_json::from_str::<Value>(trimmed) {
                                if value_asks_never(&parsed, child_display) {
                                    return true;
                                }
                                continue;
                            }
                        }
                    }
                }
                if value_asks_never(val, child_display) {
                    return true;
                }
            }
            false
        }
        Value::Array(items) => items
            .iter()
            .any(|item| value_asks_never(item, in_display_container)),
        Value::String(text) => text_asks_never(text),
        Value::Null | Value::Bool(_) | Value::Number(_) => false,
    }
}

/// Inside a free-text key, plain strings (and lists of strings) are skipped, while nested objects
/// still have their keys and non-free-text fields checked.
fn free_text_value_asks_never(value: &Value) -> bool {
    match value {
        Value::String(_) | Value::Null | Value::Bool(_) | Value::Number(_) => false,
        Value::Array(items) => items.iter().any(free_text_value_asks_never),
        Value::Object(_) => value_asks_never(value, true),
    }
}

/// Whether `text` (a tool name, slug, action, key, URL or non-prose value) names a sign-in,
/// OAuth/connection setup, identity check or payment.
fn text_asks_never(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if names_person_step(&lower) {
        return true;
    }
    let words = parts(text);
    has_phrase(&words, &PERSON_WORDS) || has_phrase(&words, &CONNECTOR_NEVER_WORDS)
}

fn has_phrase(words: &[String], phrases: &[&[&str]]) -> bool {
    phrases.iter().any(|phrase| {
        words.windows(phrase.len()).any(|window| {
            window
                .iter()
                .zip(phrase.iter())
                .all(|(part, word)| part == word || part.strip_suffix('s') == Some(word))
        })
    })
}

fn normalize_key(key: &str) -> String {
    parts(key).join("_")
}

fn is_free_text_key(norm: &str, in_display_container: bool) -> bool {
    FREE_TEXT_KEYS.contains(&norm)
        || FREE_TEXT_SUFFIXES
            .iter()
            .any(|suffix| norm.ends_with(suffix))
        || (in_display_container && matches!(norm, "value" | "name"))
}

fn is_display_container_key(norm: &str) -> bool {
    DISPLAY_CONTAINER_KEYS.contains(&norm)
}

/// `COMPOSIO_MANAGE_CONNECTIONS` (or its `mcp__...__composio_manage_connections` form).
fn is_manage_connections_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower == "composio_manage_connections" || lower.ends_with("__composio_manage_connections")
}

/// Same read-only rule as `connectors/composio/read_rule.rs`: every toolkit in `toolkits` has
/// `action == "list"`.
fn lists_connections_only(arguments: &Value) -> bool {
    let Some(toolkits) = arguments.get("toolkits").and_then(Value::as_array) else {
        return false;
    };
    !toolkits.is_empty()
        && toolkits
            .iter()
            .all(|toolkit| toolkit.get("action").and_then(Value::as_str) == Some("list"))
}
