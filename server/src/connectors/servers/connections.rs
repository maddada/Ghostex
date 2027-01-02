//! A workspace's named connections to remote MCP servers: the sealed file that holds them (each
//! with its own sign-in) and what this process knows about each right now.
//!
//! CDXC:Connectors 2026-12-11 DECISION:
//! User (Connectors Hub, Q1101 A, and "two Slacks are two named connections"): a connection to a service has a name the user sees, so two of one service ("Slack · acme", "Slack · acme-partners") live side by side, and a workspace owns its connections: a chat gets its workspace's, whatever account runs it. So connections are kept per workspace, each with its own sign-in, and named "<service> · <name>".

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::paths::GxserverPaths;

use super::super::composio::mcp_client::McpSession;
use super::super::composio::oauth::{ClientInfo, Discovery, Tokens};
use super::super::store;

/// The provider folder the sealed connections live in.
const PROVIDER: &str = "servers";

/// A connection's sign-in on its server's authorization server.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Auth {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) client: Option<ClientInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) tokens: Option<Tokens>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) discovery: Option<Discovery>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) verifier: Option<String>,
    /// The OAuth `state` this sign-in sent; the redirect must bring it back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) state_issued_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) redirect_uri: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Connection {
    /// `srv-<hex>`; rules name a connection's tools by it (`mcp:<id>.<tool>`).
    pub(crate) id: String,
    /// The service key (connectors/map/services.rs), for the map and decision 7.
    pub(crate) service: String,
    /// The service as people say it ("Linear"), or the server's host for a custom server.
    pub(crate) service_name: String,
    /// The user's name for this connection ("acme"); empty when they gave none.
    #[serde(default)]
    pub(crate) label: String,
    pub(crate) url: String,
    #[serde(default)]
    pub(crate) added_at: i64,
    /// The server answered without asking to sign in.
    #[serde(default)]
    pub(crate) open: bool,
    #[serde(default)]
    pub(super) auth: Auth,
}

impl Connection {
    /// "Linear · acme", or "Linear" without a name.
    pub(crate) fn display_name(&self) -> String {
        if self.label.trim().is_empty() {
            self.service_name.clone()
        } else {
            format!("{} · {}", self.service_name, self.label.trim())
        }
    }

    /// The address without its query or fragment, which may carry a key.
    pub(crate) fn shown_url(&self) -> String {
        match url::Url::parse(&self.url) {
            Ok(mut url) => {
                url.set_query(None);
                url.set_fragment(None);
                let _ = url.set_password(None);
                let _ = url.set_username("");
                url.to_string()
            }
            Err(_) => String::new(),
        }
    }

    /// Not one of the services the Connect dialog knows: named by its host.
    pub(crate) fn custom(&self) -> bool {
        super::catalog::find(&self.service).is_none()
    }

    /// Usable without a sign-in, or signed in.
    pub(crate) fn ready(&self) -> bool {
        self.open || self.auth.tokens.is_some()
    }

    /// This name or id, any case.
    pub(crate) fn named(&self, reference: &str) -> bool {
        let reference = reference.trim();
        self.id == reference
            || self.display_name().eq_ignore_ascii_case(reference)
            || (!self.label.is_empty() && self.label.eq_ignore_ascii_case(reference))
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Stored {
    #[serde(default)]
    pub(super) connections: Vec<Connection>,
}

/// What this process knows about one connection.
#[derive(Default)]
pub(super) struct Live {
    pub(super) session: Option<McpSession>,
    pub(super) tools: Vec<Value>,
    /// `tools/list` succeeded in this process.
    pub(super) listed: bool,
    pub(super) list_attempted_at: Option<Instant>,
    /// Why the last list failed, shown in Settings.
    pub(super) error: Option<String>,
}

struct LiveRoot {
    root: PathBuf,
    /// Each workspace's sealed file, cached once read.
    stored: HashMap<String, Stored>,
    /// Keyed by connection id (ids are unique across workspaces).
    connections: HashMap<String, Live>,
}

static LIVE: Mutex<Option<LiveRoot>> = Mutex::new(None);
/// Serializes reads/writes of a workspace's stored connections file (never held across network I/O).
///
/// CDXC:Connectors 2026-12-11 WHY:
/// Authorization servers may rotate refresh tokens (as Composio's does), so two threads renewing one connection at once would spend the same refresh token twice and sign it out; and two writers of a workspace's file would lose one's change.
/// Per-connection auth/renewal locks ([`auth_lock`]) serialize network sign-in and token refresh per connection id while [`STORE_LOCK`] only brackets fast local file read-modify-writes; lock order is strictly `auth_lock(id)` -> `STORE_LOCK`.
pub(super) static STORE_LOCK: Mutex<()> = Mutex::new(());

fn auth_locks() -> &'static Mutex<HashMap<String, Arc<Mutex<()>>>> {
    static AUTH_LOCKS: std::sync::OnceLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> =
        std::sync::OnceLock::new();
    AUTH_LOCKS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Per-connection mutex serializing OAuth discovery, token refresh, and MCP initialize for `id`
/// without stalling unrelated connections.
pub(super) fn auth_lock(id: &str) -> Arc<Mutex<()>> {
    let mut locks = lock(auth_locks());
    locks
        .entry(id.to_string())
        .or_insert_with(|| Arc::new(Mutex::new(())))
        .clone()
}

type ChangeListener = Arc<dyn Fn(&str) + Send + Sync>;
static CHANGE_LISTENER: Mutex<Option<ChangeListener>> = Mutex::new(None);

pub(super) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn with_root<R>(paths: &GxserverPaths, f: impl FnOnce(&mut LiveRoot) -> R) -> R {
    let mut live = lock(&LIVE);
    if live.as_ref().map(|live| live.root.as_path()) != Some(paths.root_dir.as_path()) {
        *live = Some(LiveRoot {
            root: paths.root_dir.clone(),
            stored: HashMap::new(),
            connections: HashMap::new(),
        });
    }
    f(live.as_mut().expect("live root was just set"))
}

/// Runs `f` on what this process knows about connection `id`.
pub(super) fn with_live<R>(paths: &GxserverPaths, id: &str, f: impl FnOnce(&mut Live) -> R) -> R {
    with_root(paths, |root| {
        f(root.connections.entry(id.to_string()).or_default())
    })
}

pub(super) fn forget_live(paths: &GxserverPaths, id: &str) {
    with_root(paths, |root| {
        root.connections.remove(id);
    });
    lock(auth_locks()).remove(id);
}

/// Called with the workspace id after its connections, their sign-ins or tools change.
pub(crate) fn set_changed_listener(listener: Arc<dyn Fn(&str) + Send + Sync>) {
    *lock(&CHANGE_LISTENER) = Some(listener);
}

pub(super) fn notify_changed(workspace: &str) {
    let listener = lock(&CHANGE_LISTENER).clone();
    if let Some(listener) = listener {
        listener(workspace);
    }
}

/// The workspace's connections. A file that doesn't open reads as none and is not cached, so a
/// locked vault is retried next time.
pub(super) fn load(paths: &GxserverPaths, workspace: &str) -> Stored {
    if let Some(stored) = with_root(paths, |root| root.stored.get(workspace).cloned()) {
        return stored;
    }
    let stored = match store::read_secret(paths, PROVIDER, workspace) {
        Ok(Some(plain)) => serde_json::from_str(&plain).unwrap_or_default(),
        Ok(None) => Stored::default(),
        Err(_) => return Stored::default(),
    };
    with_root(paths, |root| {
        root.stored
            .entry(workspace.to_string())
            .or_insert(stored)
            .clone()
    })
}

/// The workspace's file couldn't be opened (as Composio's `unreadable`).
pub(super) fn unreadable(paths: &GxserverPaths, workspace: &str) -> bool {
    matches!(
        store::read_secret(paths, PROVIDER, workspace),
        Err(store::ReadError::Unreadable)
    )
}

pub(super) fn save(paths: &GxserverPaths, workspace: &str, stored: &Stored) -> Result<(), String> {
    if stored.connections.is_empty() {
        store::remove_secret(paths, PROVIDER, workspace);
    } else {
        let plain = serde_json::to_string(stored).map_err(|error| error.to_string())?;
        store::write_secret(paths, PROVIDER, workspace, &plain)
            .map_err(|error| format!("Couldn't save the connection: {error}"))?;
    }
    with_root(paths, |root| {
        root.stored.insert(workspace.to_string(), stored.clone())
    });
    Ok(())
}

/// The connection `id` in the workspace, read fresh from the cache.
pub(super) fn get(paths: &GxserverPaths, workspace: &str, id: &str) -> Option<Connection> {
    load(paths, workspace)
        .connections
        .into_iter()
        .find(|connection| connection.id == id)
}

/// Changes connection `id` and saves; `None` when it is gone.
pub(super) fn update(
    paths: &GxserverPaths,
    workspace: &str,
    id: &str,
    change: impl FnOnce(&mut Connection),
) -> Result<Option<Connection>, String> {
    let _store_guard = lock(&STORE_LOCK);
    let mut stored = load(paths, workspace);
    let Some(connection) = stored
        .connections
        .iter_mut()
        .find(|connection| connection.id == id)
    else {
        return Ok(None);
    };
    change(connection);
    let changed = connection.clone();
    save(paths, workspace, &stored)?;
    Ok(Some(changed))
}

/// The workspace's connection a name or id names.
pub(crate) fn find(paths: &GxserverPaths, workspace: &str, reference: &str) -> Option<Connection> {
    let connections = load(paths, workspace).connections;
    connections
        .iter()
        .find(|connection| connection.id == reference.trim())
        .or_else(|| {
            connections
                .iter()
                .find(|connection| connection.named(reference))
        })
        .cloned()
}

/// Every connection of the workspace.
pub(crate) fn list(paths: &GxserverPaths, workspace: &str) -> Vec<Connection> {
    load(paths, workspace).connections
}
