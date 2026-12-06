//! The Claude desktop app's Code tab: each local session leaves a small JSON file in
//! `claude-code-sessions/<account>/<organization>/<session>.json`, while its messages are written by
//! the app's bundled Claude Code into the ordinary `~/.claude/projects/…/<cliSessionId>.jsonl`.
//! So a Code tab chat is a Claude Code chat with the app's own title: it resumes with
//! `claude --resume <cliSessionId>`, and it is listed once, under the Claude desktop app.
//!
//! CDXC:ChatImport 2026-12-03 DECISION:
//! User (import page Q6008): only local Code sessions are listed; cloud sessions live only on
//! Anthropic's servers (the importer says so in one line), and Cowork sessions
//! (`local-agent-mode-sessions/`) are left out of v1.

use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde_json::Value;

/// One local Code tab session.
#[derive(Clone, Debug)]
pub(crate) struct DesktopSession {
    pub(crate) id: String,
    pub(crate) cli_session_id: String,
    pub(crate) title: Option<String>,
    pub(crate) updated: Option<DateTime<Utc>>,
}

/// Every local Code tab session with a Claude Code id under `folders` (the first folder that has
/// any wins, as the MSIX folder shadows the classic one on Windows).
pub(crate) fn read_sessions(folders: &[PathBuf]) -> Vec<DesktopSession> {
    for folder in folders {
        let mut files = Vec::new();
        collect_json(folder, 3, &mut files);
        if files.is_empty() {
            continue;
        }
        return files.iter().filter_map(|path| read_session(path)).collect();
    }
    Vec::new()
}

fn collect_json(folder: &Path, depth: usize, files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if kind.is_dir() && depth > 0 {
            collect_json(&path, depth - 1, files);
        } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "json") {
            files.push(path);
        }
    }
}

fn read_session(path: &Path) -> Option<DesktopSession> {
    // A metadata file is a few kilobytes; anything far bigger is not one.
    if fs::metadata(path).ok()?.len() > 4 * 1024 * 1024 {
        return None;
    }
    let value: Value = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    let text = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    };
    let id = text("sessionId")?;
    // Cloud sessions have no local transcript and no Claude Code id.
    if !id.starts_with("local_") {
        return None;
    }
    let cli_session_id = text("cliSessionId")?.to_lowercase();
    Some(DesktopSession {
        id,
        cli_session_id,
        title: text("title"),
        updated: ["lastActivityAt", "updatedAt", "createdAt"]
            .iter()
            .find_map(|key| timestamp(value.get(*key)?)),
    })
}

/// An ISO time, or a Unix time in seconds or milliseconds.
pub(crate) fn timestamp(value: &Value) -> Option<DateTime<Utc>> {
    if let Some(text) = value.as_str() {
        return DateTime::parse_from_rfc3339(text.trim())
            .ok()
            .map(|time| time.with_timezone(&Utc));
    }
    let number = value.as_f64()?;
    if number > 100_000_000_000.0 {
        DateTime::from_timestamp_millis(number as i64)
    } else {
        DateTime::from_timestamp(number as i64, 0)
    }
}
