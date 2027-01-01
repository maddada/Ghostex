//! Which Claude accounts are signed in to a workspace's Slack on this computer: names and times
//! only, in `<gxserver root>/connectors/claude-slack.json`. The sign-in itself is Claude Code's, in
//! the account's own folder; Ghostex never reads it.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::paths::GxserverPaths;
use crate::platform::kept_file::read_json_to_change;

use super::super::store::file_stem;

/// Slack's own MCP server, and Claude's app in Slack: what Slack's plugin for Claude Code uses.
const SLACK_MCP_URL: &str = "https://mcp.slack.com/mcp";
const CLAUDE_SLACK_CLIENT_ID: &str = "1601185624273.8899143856786";
/// The only return address Claude's Slack app allows, so one sign-in runs at a time.
pub(super) const CALLBACK_PORT: u16 = 3118;
/// What claude.ai's own Slack connector asks for (2026-06-13).
///
/// CDXC:Connectors 2026-12-28 WHY:
/// A Slack admin approves an app together with its permissions, so asking for more than claude.ai's connector (Slack's plugin also asks for file uploads, lists, pins and to-dos) could need a new approval in a company where the connector already works.
const SCOPES: &str = "search:read.public search:read.private search:read.mpim search:read.im search:read.files search:read.users chat:write channels:history groups:history mpim:history im:history canvases:read canvases:write users:read users:read.email reactions:write reactions:read emoji:read files:read channels:write groups:write im:write mpim:write channels:read groups:read mpim:read";

/// Workspace id -> Claude account identity (`email:org`, lower case) -> when it signed in.
#[derive(Default, Serialize, Deserialize)]
struct Store {
    #[serde(default)]
    workspaces: BTreeMap<String, BTreeMap<String, String>>,
    /// Workspace id -> its server's name in Claude, kept when the workspace is renamed.
    #[serde(default)]
    names: BTreeMap<String, String>,
}

static LOCK: Mutex<()> = Mutex::new(());

fn file(paths: &GxserverPaths) -> PathBuf {
    paths.root_dir.join("connectors").join("claude-slack.json")
}

fn key(identity: &str) -> String {
    identity.trim().to_ascii_lowercase()
}

fn read(paths: &GxserverPaths) -> Store {
    std::fs::read(file(paths))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn change(paths: &GxserverPaths, change: impl FnOnce(&mut Store)) -> Result<(), String> {
    let _guard = LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let path = file(paths);
    let mut store: Store = read_json_to_change(&path)?;
    change(&mut store);
    store.workspaces.retain(|_, accounts| !accounts.is_empty());
    let bytes = serde_json::to_vec_pretty(&store).map_err(|error| error.to_string())?;
    let temporary = path.with_extension("json.tmp");
    std::fs::create_dir_all(path.parent().unwrap_or(&paths.root_dir))
        .and_then(|()| std::fs::write(&temporary, bytes))
        .and_then(|()| std::fs::rename(&temporary, &path))
        .map_err(|error| error.to_string())
}

pub(in crate::connectors) fn signed_in(
    paths: &GxserverPaths,
    workspace: &str,
    identity: &str,
) -> bool {
    read(paths)
        .workspaces
        .get(workspace)
        .is_some_and(|accounts| accounts.contains_key(&key(identity)))
}

/// Whether any account is signed in to this workspace's Slack.
pub(super) fn in_use(paths: &GxserverPaths, workspace: &str) -> bool {
    read(paths).workspaces.contains_key(workspace)
}

pub(super) fn set_signed_in(
    paths: &GxserverPaths,
    workspace: &str,
    identity: &str,
    signed_in: bool,
) -> Result<(), String> {
    change(paths, |store| {
        let accounts = store.workspaces.entry(workspace.to_string()).or_default();
        if signed_in {
            accounts.insert(key(identity), crate::domain::params::now_iso());
        } else {
            accounts.remove(&key(identity));
        }
    })
}

/// The server's name in Claude, once an account signed in: people read it in their chats.
pub(super) fn server_name(paths: &GxserverPaths, workspace: &str) -> Option<String> {
    read(paths).names.remove(workspace)
}

/// The same, made from the workspace's name ("slack-work") the first time. Claude files a sign-in
/// under the server's name and settings, so each workspace has a name of its own for good.
pub(super) fn name_server(
    paths: &GxserverPaths,
    workspace: &str,
    workspace_name: &str,
) -> Result<String, String> {
    if let Some(name) = server_name(paths, workspace) {
        return Ok(name);
    }
    let words = workspace_name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join("-")
        .to_ascii_lowercase();
    let short: String = words.chars().take(20).collect();
    let base = format!("slack-{short}").trim_end_matches('-').to_string();
    let mut chosen = String::new();
    change(paths, |store| {
        // Another account's sign-in may have named it meanwhile.
        if let Some(name) = store.names.get(workspace) {
            chosen = name.clone();
            return;
        }
        chosen = (1..)
            .map(|n| {
                if n == 1 {
                    base.clone()
                } else {
                    format!("{base}-{n}")
                }
            })
            .find(|name| !store.names.values().any(|taken| taken == name))
            .unwrap_or_default();
        store.names.insert(workspace.to_string(), chosen.clone());
    })?;
    Ok(chosen)
}

/// The server as Claude's `mcpServers` takes it. The sign-in belongs to exactly this text: a change
/// here signs every account out of Slack.
pub(super) fn server_config() -> Value {
    json!({
        "type": "http",
        "url": SLACK_MCP_URL,
        "oauth": {
            "clientId": CLAUDE_SLACK_CLIENT_ID,
            "callbackPort": CALLBACK_PORT,
            "scopes": SCOPES,
        },
    })
}

/// The folder a workspace's Slack is signed in from. `claude mcp login` needs the server in Claude's
/// settings; `-s local` files it under this folder only, so no chat elsewhere loads it.
pub(super) fn sign_in_folder(paths: &GxserverPaths, workspace: &str) -> std::io::Result<PathBuf> {
    let folder = paths
        .root_dir
        .join("connectors")
        .join("claude-slack")
        .join(file_stem(workspace));
    std::fs::create_dir_all(&folder)?;
    Ok(folder)
}
