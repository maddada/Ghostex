//! Read-only detection of `claude.ai` MCP connectors per Claude account.
//!
//! Claude Code records the `claude.ai` connectors it has seen connected on an account in that
//! account's local `.claude.json` under `claudeAiMcpEverConnected` (for example `"claude.ai Slack"`,
//! `"claude.ai Linear"`, `"claude.ai Gmail"`). We read only those local profile JSON files (never
//! Keychain, tokens, or network endpoints), memoized by modification time and size.
//!
//! Because `claudeAiMcpEverConnected` is updated by Claude Code itself when a session runs on that
//! account, an account whose local profile file does not exist yet (or has no
//! `claudeAiMcpEverConnected` entry) reports `detected: false` rather than guessing.

use std::path::{Path, PathBuf};

use serde::Serialize;

use super::claude_resets::ClaudeSlot;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClaudeAiConnectorsSummary {
    /// True when at least one matching local `.claude.json` contained `claudeAiMcpEverConnected`.
    pub(crate) detected: bool,
    /// Display names of detected `claude.ai` connectors (for example `"Slack"`, `"Linear"`).
    pub(crate) apps: Vec<String>,
    /// Whether Slack was detected among `apps`.
    pub(crate) slack: bool,
    /// Whether Linear was detected among `apps`.
    pub(crate) linear: bool,
}

/// Reads the `claude.ai` connector summary for one Claude account from its local `.claude.json`
/// profile file(s): the slot's cswap session profile and, when the default login matches this
/// account's identity, `~/.claude.json`.
pub(crate) fn read_account_claude_ai_connectors(
    home: &Path,
    slot: &str,
    identity: &str,
) -> ClaudeAiConnectorsSummary {
    let mut candidate_paths: Vec<(PathBuf, bool)> = Vec::new();
    let expected_identity = identity.trim().to_ascii_lowercase();
    let trimmed_slot = slot.trim();
    if !trimmed_slot.is_empty() {
        if let Ok(claude_slot) = ClaudeSlot::read(home, trimmed_slot) {
            let session_file = PathBuf::from(claude_slot.session_dir()).join(".claude.json");
            let slot_identity_matches = expected_identity.is_empty()
                || claude_slot
                    .identity()
                    .trim()
                    .eq_ignore_ascii_case(&expected_identity);
            if slot_identity_matches {
                candidate_paths.push((session_file, false));
            } else {
                candidate_paths.push((session_file, true));
            }
            if claude_slot.names_default_login(home) {
                candidate_paths.push((ghostex_paths::agent_homes::claude_json_path(home), true));
            }
        }
    }
    // Also check the default `~/.claude.json` if its `oauthAccount` identity matches this account.
    let default_json = ghostex_paths::agent_homes::claude_json_path(home);
    if !candidate_paths.iter().any(|(p, _)| p == &default_json) {
        candidate_paths.push((default_json, true));
    }

    let mut detected = false;
    let mut apps: Vec<String> = Vec::new();

    for (path, require_identity_match) in candidate_paths {
        let Some((file_identity, entries)) = read_file_connectors_memoized(&path) else {
            continue;
        };
        if require_identity_match {
            let matches = !expected_identity.is_empty()
                && file_identity
                    .as_deref()
                    .is_some_and(|found| found.eq_ignore_ascii_case(&expected_identity));
            if !matches {
                continue;
            }
        } else if let Some(found) = file_identity.as_deref() {
            if !expected_identity.is_empty() && !found.eq_ignore_ascii_case(&expected_identity) {
                continue;
            }
        }
        if let Some(entries) = entries {
            detected = true;
            for entry in entries {
                if !apps
                    .iter()
                    .any(|existing| existing.eq_ignore_ascii_case(&entry))
                {
                    apps.push(entry);
                }
            }
        }
    }

    // What the Claude logins helper's last check of this login listed (connectors/claude_logins/
    // seen.rs): a connector added on claude.ai shows before a chat on the login has run.
    for app in crate::connectors::seen_claude_ai_apps(identity) {
        detected = true;
        if !apps
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(&app))
        {
            apps.push(app);
        }
    }

    let slack = apps.iter().any(|app| is_slack_connector(app));
    let linear = apps.iter().any(|app| is_linear_connector(app));
    ClaudeAiConnectorsSummary {
        detected,
        apps,
        slack,
        linear,
    }
}

/// The `claude.ai` connectors one `.claude.json` records, whoever it belongs to: for a session
/// whose login Ghostex doesn't track (its own `CLAUDE_CONFIG_DIR`, or the default login).
pub(crate) fn read_file_claude_ai_connectors(claude_json: &Path) -> Vec<String> {
    read_file_connectors_memoized(claude_json)
        .and_then(|(_, entries)| entries)
        .unwrap_or_default()
}

/// The account folder (`CLAUDE_CONFIG_DIR`) Claude Swap runs a saved login in.
pub(crate) fn account_config_dir(home: &Path, slot: &str) -> Option<PathBuf> {
    ClaudeSlot::read(home, slot.trim())
        .ok()
        .map(|slot| PathBuf::from(slot.session_dir()))
}

fn read_file_connectors_memoized(path: &Path) -> Option<(Option<String>, Option<Vec<String>>)> {
    let summary = super::claude_json_cache::read_claude_json_summary(path)?;
    Some((
        summary.trimmed_login_identity(),
        summary.claude_ai_mcp_ever_connected,
    ))
}

fn is_slack_connector(label: &str) -> bool {
    let lower = label.trim().to_ascii_lowercase();
    lower == "slack" || lower.split_whitespace().any(|word| word == "slack")
}

fn is_linear_connector(label: &str) -> bool {
    let lower = label.trim().to_ascii_lowercase();
    lower == "linear" || lower.split_whitespace().any(|word| word == "linear")
}
