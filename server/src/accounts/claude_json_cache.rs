//! Shared `(path, mtime, len)` cache for small fields extracted from Claude Code's `.claude.json`.
//!
//! `~/.claude.json` frequently grows past 1 MB because Claude Code stores per-project history and
//! settings inside it, while multiple Ghostex background loops (`claude_resets`,
//! `session_identity`, `claude_connectors`) repeatedly query a few tiny fields from it. Caching
//! only the extracted summary by `(PathBuf, mtime, len)` drops the full JSON DOM immediately after
//! parse so unchanged files cost one `stat()` instead of a multi-megabyte read + parse.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use serde_json::Value;

const MAX_CACHED_PATHS: usize = 64;

type FileStamp = (Option<SystemTime>, u64);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ClaudeJsonSummary {
    pub(crate) email_address: Option<String>,
    pub(crate) organization_uuid: Option<String>,
    pub(crate) claude_ai_mcp_ever_connected: Option<Vec<String>>,
    /// Claude was set up with an API key, Bedrock, Vertex or Foundry instead of a subscription.
    pub(crate) without_subscription: bool,
}

impl ClaudeJsonSummary {
    /// Exact `email:org` identity used by `session_identity::login_identity`.
    pub(crate) fn login_identity(&self) -> Option<String> {
        let email = self.email_address.as_deref()?;
        let org = self.organization_uuid.as_deref()?;
        if email.is_empty() || org.is_empty() {
            return None;
        }
        Some(format!("{}:{org}", email.to_lowercase()))
    }

    /// Trimmed ASCII-lowercased `email:org` identity used by `claude_connectors`.
    pub(crate) fn trimmed_login_identity(&self) -> Option<String> {
        let email = self.email_address.as_deref()?.trim();
        let org = self.organization_uuid.as_deref()?.trim();
        if email.is_empty() || org.is_empty() {
            return None;
        }
        Some(format!("{}:{org}", email.to_ascii_lowercase()))
    }
}

fn cache() -> &'static Mutex<HashMap<PathBuf, (FileStamp, ClaudeJsonSummary)>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, (FileStamp, ClaudeJsonSummary)>>> =
        OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// Reads the small extracted summary of `path` (a `.claude.json` file), reusing the cached entry
/// whenever `(mtime, len)` is unchanged. Returns `None` when the file is missing, unreadable, or
/// invalid JSON. Only successful parses are cached so transient read failures (e.g. descriptor
/// exhaustion or concurrent writes) retry on the next call instead of sticking under the same
/// file stamp.
pub(crate) fn read_claude_json_summary(path: &Path) -> Option<ClaudeJsonSummary> {
    let Ok(meta) = std::fs::metadata(path) else {
        if let Ok(mut guard) = cache().lock() {
            guard.remove(path);
        }
        return None;
    };
    let stamp = (meta.modified().ok(), meta.len());
    if let Ok(guard) = cache().lock() {
        if let Some((known_stamp, summary)) = guard.get(path) {
            if *known_stamp == stamp {
                return Some(summary.clone());
            }
        }
    }
    let summary = parse_claude_json_summary(path);
    if let Ok(mut guard) = cache().lock() {
        if let Some(ref parsed) = summary {
            if guard.len() >= MAX_CACHED_PATHS && !guard.contains_key(path) {
                guard.clear();
            }
            guard.insert(path.to_path_buf(), (stamp, parsed.clone()));
        } else {
            guard.remove(path);
        }
    }
    summary
}

/// The email Claude Code is signed in with on this computer.
pub(crate) fn claude_login_email(home: &Path) -> Option<String> {
    read_claude_json_summary(&ghostex_paths::agent_homes::claude_json_path(&home))?
        .email_address
        .filter(|email| !email.trim().is_empty())
}

fn parse_claude_json_summary(path: &Path) -> Option<ClaudeJsonSummary> {
    let raw = std::fs::read(path).ok()?;
    let data: Value = serde_json::from_slice(&raw).ok()?;
    let account = data.get("oauthAccount");
    let email_address = account
        .and_then(|account| account.get("emailAddress"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let organization_uuid = account
        .and_then(|account| account.get("organizationUuid"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let claude_ai_mcp_ever_connected = data
        .get("claudeAiMcpEverConnected")
        .and_then(extract_connector_names);
    let approved_key = data["customApiKeyResponses"]["approved"]
        .as_array()
        .is_some_and(|keys| !keys.is_empty());
    let without_subscription = approved_key
        || data["primaryApiKey"]
            .as_str()
            .is_some_and(|key| !key.is_empty())
        || (account.is_none() && data["hasCompletedOnboarding"] == true);
    Some(ClaudeJsonSummary {
        without_subscription,
        email_address,
        organization_uuid,
        claude_ai_mcp_ever_connected,
    })
}

fn extract_connector_names(value: &Value) -> Option<Vec<String>> {
    let mut names = Vec::new();
    match value {
        Value::Array(items) => {
            for item in items {
                if let Some(raw) = item.as_str() {
                    if let Some(label) = normalize_connector_label(raw) {
                        if !names
                            .iter()
                            .any(|existing: &String| existing.eq_ignore_ascii_case(&label))
                        {
                            names.push(label);
                        }
                    }
                }
            }
            Some(names)
        }
        Value::Object(map) => {
            for (key, val) in map {
                if matches!(val, Value::Bool(false) | Value::Null) {
                    continue;
                }
                if let Some(label) = normalize_connector_label(key) {
                    if !names
                        .iter()
                        .any(|existing: &String| existing.eq_ignore_ascii_case(&label))
                    {
                        names.push(label);
                    }
                }
            }
            Some(names)
        }
        _ => None,
    }
}

fn normalize_connector_label(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let stripped = if lower.starts_with("claude.ai ") {
        &trimmed["claude.ai ".len()..]
    } else if lower.starts_with("claude_ai_") {
        &trimmed["claude_ai_".len()..]
    } else if lower.starts_with("mcp__claude_ai_") {
        &trimmed["mcp__claude_ai_".len()..]
    } else {
        trimmed
    };
    let cleaned = stripped.replace('_', " ").trim().to_string();
    (!cleaned.is_empty()).then_some(cleaned)
}
