//! What kind of tool call a request is about.

use super::*;

pub(super) const MAX_RAW_INPUT_DEPTH: usize = 16;

/// High-level category of an ACP `toolCall` for approval evaluation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolCategory {
    /// `read`, `search`, `think` (without shell/command fields): never asked.
    ReadOnly,
    /// `edit`, `delete`, `move` (without shell/command fields): auto-approved in `Auto-edits` only
    /// when every resolved target path stays strictly inside `cwd` or a configured writable root.
    FileMutation,
    /// `execute`, `fetch`, `switch_mode`, `other`, omitted/unknown, or any call carrying a command
    /// field in `rawInput`: always asked in `Ask` and `Auto-edits`.
    Other,
}

pub(super) fn canonical_key(raw: &str) -> String {
    raw.chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .map(|ch| ch.to_ascii_lowercase())
        .collect()
}

fn is_command_key(norm: &str) -> bool {
    matches!(
        norm,
        "command"
            | "commandline"
            | "cmd"
            | "cmdline"
            | "script"
            | "shell"
            | "shellcommand"
            | "argv"
            | "exec"
    )
}

/// Keys that hold raw file content / replacement text / patch text and must NEVER be JSON-parsed
/// or searched for command keys (otherwise editing `mcp.json` or `tasks.json` containing
/// `"command"` would falsely downgrade to a shell command).
pub(super) fn is_file_body_key(norm: &str) -> bool {
    matches!(
        norm,
        "content"
            | "contents"
            | "filecontent"
            | "newfilecontent"
            | "sourcecode"
            | "newsource"
            | "text"
            | "newtext"
            | "oldtext"
            | "newcontent"
            | "oldcontent"
            | "newstring"
            | "oldstring"
            | "newstr"
            | "oldstr"
            | "replacement"
            | "replacementcontent"
            | "targetcontent"
            | "codecontent"
            | "code"
            | "body"
            | "data"
            | "snippet"
            | "oldsnippet"
            | "newsnippet"
            | "inserttext"
            | "search"
            | "replace"
            | "before"
            | "after"
            | "patch"
            | "patchtext"
            | "diff"
            | "difftext"
            | "unifieddiff"
            | "rawpatch"
    )
}

fn raw_input_contains_command(value: &Value, depth: usize) -> bool {
    if depth > MAX_RAW_INPUT_DEPTH {
        return true;
    }
    match value {
        // Only JSON-parse a top-level stringified `rawInput` (depth == 0), NEVER nested file-body
        // strings such as `Content: "{\"command\": ...}"` when editing JSON config files.
        Value::String(text) if depth == 0 => {
            let trimmed = text.trim();
            if trimmed.starts_with('{') || trimmed.starts_with('[') {
                match serde_json::from_str::<Value>(trimmed) {
                    Ok(parsed) => raw_input_contains_command(&parsed, depth + 1),
                    Err(_) => false,
                }
            } else {
                false
            }
        }
        Value::Array(items) => items
            .iter()
            .any(|item| raw_input_contains_command(item, depth + 1)),
        Value::Object(map) => {
            for (key, val) in map {
                let norm = canonical_key(key);
                if is_command_key(&norm) {
                    let non_empty = match val {
                        Value::Null => false,
                        Value::String(s) => !s.trim().is_empty(),
                        Value::Array(arr) => !arr.is_empty(),
                        _ => true,
                    };
                    if non_empty {
                        return true;
                    }
                }
                if is_file_body_key(&norm) && val.is_string() {
                    continue;
                }
                if raw_input_contains_command(val, depth + 1) {
                    return true;
                }
            }
            false
        }
        _ => false,
    }
}

pub fn classify_tool_call(params: &Value) -> ToolCategory {
    if let Some(raw_input) = params.pointer("/toolCall/rawInput") {
        if raw_input_contains_command(raw_input, 0) {
            return ToolCategory::Other;
        }
    }
    let kind = params
        .pointer("/toolCall/kind")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_default();
    match kind.as_str() {
        "read" | "search" | "think" => ToolCategory::ReadOnly,
        "edit" | "delete" | "move" => ToolCategory::FileMutation,
        _ => ToolCategory::Other,
    }
}
