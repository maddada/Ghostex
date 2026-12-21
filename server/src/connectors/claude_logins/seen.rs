//! What Ghostex itself saw of each Claude login: the claude.ai connectors its last check listed, and
//! the MCP servers Ghostex added to it with how they stood at that check. Kept by login (its
//! `email:org` identity) in `<gxserver root>/connectors/claude-logins.json`; holds names only.
//!
//! CDXC:Connectors 2026-12-11 WHY:
//! Claude Code writes a login's claude.ai connectors to its `.claude.json` (`claudeAiMcpEverConnected`) only when a session on that login connects one, so a connector the user just added on claude.ai stayed off the map until some chat ran. The check's own list is kept here and read with that file's, never instead of it, so a failed check can't hide a connector the file has.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AddedServer {
    pub(super) service: String,
    pub(super) url: String,
    /// `mcp_status`'s word at the last check (`connected`, `needs-auth`, `failed`, `pending`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) status: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Login {
    #[serde(default)]
    pub(super) claude_ai: Vec<String>,
    /// By the server's name in Claude's settings.
    #[serde(default)]
    pub(super) added: BTreeMap<String, AddedServer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) checked_at: Option<String>,
}

type Logins = BTreeMap<String, Login>;

fn file() -> PathBuf {
    crate::paths::get_gxserver_paths(None)
        .root_dir
        .join("connectors")
        .join("claude-logins.json")
}

/// The file as last read, by its modification time.
static MEMO: Mutex<Option<(Option<SystemTime>, Logins)>> = Mutex::new(None);

fn read_all() -> Logins {
    let path = file();
    let stamp = std::fs::metadata(&path)
        .and_then(|meta| meta.modified())
        .ok();
    let mut memo = MEMO.lock().unwrap_or_else(|error| error.into_inner());
    if let Some((known, logins)) = memo.as_ref() {
        if *known == stamp {
            return logins.clone();
        }
    }
    let logins: Logins = std::fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    *memo = Some((stamp, logins.clone()));
    logins
}

fn key(identity: &str) -> String {
    identity.trim().to_ascii_lowercase()
}

pub(super) fn update(identity: &str, change: impl FnOnce(&mut Login)) {
    let mut logins = read_all();
    change(logins.entry(key(identity)).or_default());
    let path = file();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(text) = serde_json::to_vec_pretty(&logins) {
        let _ = std::fs::write(&path, text);
    }
    let stamp = std::fs::metadata(&path)
        .and_then(|meta| meta.modified())
        .ok();
    *MEMO.lock().unwrap_or_else(|error| error.into_inner()) = Some((stamp, logins));
}

pub(super) fn login(identity: &str) -> Login {
    read_all().remove(&key(identity)).unwrap_or_default()
}

/// The claude.ai connectors Ghostex's last check of this login listed (display names, "Linear").
pub(crate) fn seen_claude_ai_apps(identity: &str) -> Vec<String> {
    if identity.trim().is_empty() {
        return Vec::new();
    }
    login(identity).claude_ai
}

/// The servers Ghostex added to this login that its last check found connected, by name.
pub(crate) fn connected_added_servers(identity: &str) -> Vec<String> {
    if identity.trim().is_empty() {
        return Vec::new();
    }
    login(identity)
        .added
        .into_iter()
        .filter(|(_, server)| server.status.as_deref() == Some("connected"))
        .map(|(name, _)| name)
        .collect()
}
