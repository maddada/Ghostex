//! Files a feedback report or follow-up attaches besides screenshots: logs, text, Markdown, JSON
//! and zip archives (`ghostex feedback send|comment --attach <file>`).

use base64::Engine as _;
use serde_json::{json, Value};

/// CDXC:Feedback 2026-12-11 WHY:
/// An agent that files reports keeps its research in a Markdown file and links it so the issue
/// stays short (GitHub #1572), so a report may carry a few files the relay stores and links under
/// "### Attachments". The kinds and limits mirror the relay's (`ATTACHMENT_TYPES` and `LIMITS` in
/// the relay checkout's src/validate.ts), so a wrong file is refused here before anything uploads:
/// three files of 2 MiB keep the whole request near the relay's 44 MiB cap with five screenshots.
/// SEE-ALSO: the relay checkout's src/files.ts, server/src/constants.rs
/// (`GXSERVER_FEEDBACK_BODY_LIMIT_BYTES`).
pub(super) const FEEDBACK_MAX_ATTACHMENTS: usize = 3;
pub(super) const FEEDBACK_ATTACHMENT_MAX_BYTES: usize = 2 * 1024 * 1024;
const ATTACHMENT_NAME_MAX_CHARS: usize = 100;
const ATTACHMENT_EXTENSIONS: [&str; 6] = ["txt", "log", "md", "jsonl", "json", "zip"];

pub(super) struct FeedbackAttachment {
    name: String,
    data_base64: String,
}

impl FeedbackAttachment {
    /// The `attachments` list of a request: `[{ name, dataBase64 }]`, at most three.
    pub(super) fn from_params(
        params: &serde_json::Map<String, Value>,
    ) -> Result<Vec<Self>, String> {
        let raw = match params.get("attachments") {
            None | Some(Value::Null) => return Ok(Vec::new()),
            Some(Value::Array(attachments)) => attachments,
            Some(_) => return Err(String::from("attachments must be a list.")),
        };
        if raw.len() > FEEDBACK_MAX_ATTACHMENTS {
            return Err(format!("Attach at most {FEEDBACK_MAX_ATTACHMENTS} files."));
        }
        raw.iter().map(Self::from_param).collect()
    }

    fn from_param(value: &Value) -> Result<Self, String> {
        let name = attachment_name(value["name"].as_str().unwrap_or_default());
        let extension = name
            .rsplit_once('.')
            .map(|(_, extension)| extension.to_ascii_lowercase())
            .unwrap_or_default();
        if !ATTACHMENT_EXTENSIONS.contains(&extension.as_str()) {
            return Err(format!(
                "{} can't be attached: attach .txt, .log, .md, .jsonl, .json or .zip files (zip anything else).",
                display_name(&name)
            ));
        }
        let data_base64: String = value["dataBase64"]
            .as_str()
            .unwrap_or_default()
            .chars()
            .filter(|character| !character.is_whitespace())
            .collect();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(&data_base64)
            .map_err(|_| format!("{name} is not valid base64."))?;
        if bytes.is_empty() {
            return Err(format!("{name} is empty."));
        }
        if bytes.len() > FEEDBACK_ATTACHMENT_MAX_BYTES {
            return Err(format!(
                "{name} is larger than 2 MB: trim it to the part that matters, or zip it."
            ));
        }
        if let Err(problem) = check_content(&bytes, &extension) {
            return Err(format!("{name} {problem}"));
        }
        Ok(Self { name, data_base64 })
    }

    pub(super) fn to_json(&self) -> Value {
        json!({ "name": self.name, "dataBase64": self.data_base64 })
    }

    /// What a dry run shows: the name and size, not the data.
    pub(super) fn dry_run_json(&self) -> Value {
        let padding = self
            .data_base64
            .bytes()
            .rev()
            .take_while(|byte| *byte == b'=')
            .count();
        json!({ "name": self.name, "bytes": self.data_base64.len() / 4 * 3 - padding })
    }
}

/// The relay keeps letters, digits, spaces and `. _ -` of the file name (no folders).
fn attachment_name(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or_default();
    let cleaned: String = base
        .chars()
        .filter(|character| character.is_ascii_alphanumeric() || " ._-".contains(*character))
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if cleaned.chars().count() <= ATTACHMENT_NAME_MAX_CHARS {
        return cleaned;
    }
    let extension = cleaned
        .rsplit_once('.')
        .map(|(_, extension)| format!(".{extension}"))
        .unwrap_or_default();
    let keep = ATTACHMENT_NAME_MAX_CHARS.saturating_sub(extension.chars().count());
    format!(
        "{}{extension}",
        cleaned.chars().take(keep).collect::<String>()
    )
}

fn display_name(name: &str) -> String {
    if name.is_empty() {
        String::from("This file")
    } else {
        name.to_string()
    }
}

/// Text kinds must be UTF-8 without NUL bytes, JSON must parse, a zip must start like one.
fn check_content(bytes: &[u8], extension: &str) -> Result<(), &'static str> {
    if extension == "zip" {
        return if bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"PK\x05\x06") {
            Ok(())
        } else {
            Err("is not a zip archive.")
        };
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "is not a UTF-8 text file.")?;
    if text.contains('\0') {
        return Err("is not a text file.");
    }
    if extension == "json" && serde_json::from_str::<Value>(text).is_err() {
        return Err("is not valid JSON (name it .txt to send it as text).");
    }
    Ok(())
}
