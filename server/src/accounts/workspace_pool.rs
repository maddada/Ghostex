//! Shared workspace account-pool helper for every automatic account switcher and limit-wait manager
//! (`recovery.rs`, `autopilot.rs`, `login_expired.rs`, `disabled.rs`, `model_fallback.rs`,
//! `wake_account.rs`, `limit_wait.rs`), and for a new session's account (`agents/launch_plan.rs`).
//! A chat whose Space ticked accounts of the provider gets those instead (`space_pool.rs`).
//!
//! Returns `None` when Workspaces is off, the provider is not Claude, the session skips workspace
//! context (GBot API chats, Help chats), or the project's workspace does not pin any Claude
//! accounts. In all those cases, callers behave identically to unscoped provider-wide pools.

use super::model::{Provider, Registry};
use crate::domain::DomainStateError;
use ghostex_gx_core::flow_lanes::FlowSpaceRef;
use rusqlite::Connection;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

/// The only accounts Ghostex picks for a session by itself, by id. Never empty.
#[derive(Clone, Debug)]
pub(crate) struct Pool {
    pub(super) ids: Vec<String>,
    /// The Space whose accounts they are; `None` for a workspace's.
    pub(super) space: Option<FlowSpaceRef>,
    /// The names of the Space's accounts this computer doesn't have; empty for one it can't name.
    pub(super) away: Vec<String>,
}

impl Pool {
    /// Whether a new session of `provider` launched with `command` starts by these accounts rather
    /// than by the Account for new sessions rule: a Space's always, a workspace's while one of them
    /// can be picked.
    pub(crate) fn decides(&self, registry: &Registry, provider: Provider, command: &str) -> bool {
        self.space.is_some() || {
            let snapshot = super::runtime::current_snapshot();
            let model = super::default_account::launch_model(provider, Some(command));
            super::default_account::quick_launch_account_from_pool(
                registry, &snapshot, provider, &model, self,
            )
            .is_some()
        }
    }

    /// Says that a Space's accounts can't start this chat here. Nothing for a workspace's, whose
    /// chats start by the Account for new sessions rule then.
    pub(crate) fn refuse_unusable(&self) -> Result<(), DomainStateError> {
        let Some(space) = &self.space else {
            return Ok(());
        };
        Err(DomainStateError {
            code: super::launch::ACCOUNT_UNAVAILABLE,
            message: format!(
                "None of the accounts {} uses can be used on this computer. Pick another account for this chat, or sign in to one of them in Settings > Accounts.",
                space.name
            ),
        })
    }
}

impl std::ops::Deref for Pool {
    type Target = [String];

    fn deref(&self) -> &[String] {
        &self.ids
    }
}

/// Returns the accounts `session`'s Space ticked, else the Claude account IDs pinned by `project`'s
/// workspace, or `None` when automatic switches should stay unscoped (non-Claude provider,
/// Workspaces off, workspace-skipped chat, or no accounts pinned on that workspace).
pub(super) fn session_pool(
    db: &Connection,
    project: &Value,
    session: &Value,
    provider: Provider,
) -> Option<Pool> {
    super::space_pool::of_session(db, session, provider)
        .or_else(|| of_workspace(db, project, session, provider))
}

/// The accounts `project`'s workspace pins for `session`, whatever its Space ticked.
pub(super) fn of_workspace(
    db: &Connection,
    project: &Value,
    session: &Value,
    provider: Provider,
) -> Option<Pool> {
    if provider != Provider::Claude || !crate::workspaces::workspaces_feature_enabled() {
        return None;
    }
    if crate::workspaces::session_skips_workspace_context(
        project,
        session.get("runtimeSettings").and_then(Value::as_object),
    ) {
        return None;
    }
    crate::workspaces::project_claude_account_ids(db, project)
        .ok()
        .and_then(workspace)
}

/// A workspace's accounts as a pool; `None` when it picks none.
fn workspace(ids: Vec<String>) -> Option<Pool> {
    (!ids.is_empty()).then_some(Pool {
        ids,
        space: None,
        away: Vec::new(),
    })
}

/// The accounts a session about to be made in `project` picks from ([`session_pool`]): `runtime`
/// is its settings so far, `params` its create. `None` follows the Account for new sessions rule.
pub(crate) fn new_session_pool(
    db: &Connection,
    project: &Value,
    runtime: &Map<String, Value>,
    params: &Map<String, Value>,
    provider: Provider,
) -> Result<Option<Pool>, DomainStateError> {
    if let Some(pool) = super::space_pool::of_new_session(db, project, runtime, params, provider) {
        return Ok(Some(pool));
    }
    if provider != Provider::Claude
        || crate::workspaces::session_skips_workspace_context(project, Some(runtime))
    {
        return Ok(None);
    }
    crate::workspaces::project_claude_account_ids(db, project).map(workspace)
}

/// Whether `account_id` belongs to the optional workspace pool (`None` or empty allows all).
pub(super) fn in_pool(account_id: &str, allowed_ids: Option<&[String]>) -> bool {
    match allowed_ids {
        Some(ids) if !ids.is_empty() => ids.iter().any(|id| id == account_id),
        _ => true,
    }
}

/// Stable episode key for `limit_wait`: returns the plain provider ID (`"claude"`, `"codex"`) when
/// unscoped so existing episodes and notification IDs stay unchanged, or `"<provider>:pool:<hash>"`
/// for a workspace-pinned account set so each pool tracks its own single exhaustion episode, or
/// `"<provider>:space:<id>"`, so a Space has one notice however many of its chats wait.
pub(super) fn pool_key(provider: Provider, pool: Option<&Pool>) -> String {
    let Some(pool) = pool else {
        return provider.id().to_string();
    };
    if let Some(space) = &pool.space {
        return format!("{}:space:{}", provider.id(), space.id);
    }
    let mut sorted: Vec<&str> = pool.iter().map(String::as_str).collect();
    sorted.sort_unstable();
    sorted.dedup();
    let mut hasher = Sha256::new();
    for id in sorted {
        hasher.update(id.as_bytes());
        hasher.update([0u8]);
    }
    let digest = hex::encode(hasher.finalize());
    format!("{}:pool:{}", provider.id(), &digest[..12])
}

/// Recovers the provider from a [`pool_key`] (`"claude"`, `"codex"`, `"claude:pool:..."`,
/// `"codex:space:..."`).
pub(super) fn provider_from_pool_key(key: &str) -> Option<Provider> {
    match key.split(':').next() {
        Some("claude") => Some(Provider::Claude),
        Some("codex") => Some(Provider::Codex),
        _ => None,
    }
}
