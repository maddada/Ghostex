//! CDXC:SessionChat 2026-09-05 DECISION:
//! User: model selection is always available, including during a turn; if delivery cannot succeed, queue it for the next opportunity.
//! User: try the change immediately, even while working; only retain it when the terminal cannot accept it. This supersedes waiting for an idle turn boundary.
//! One durable desired selection per session coalesces repeated choices, survives disconnects and restarts, and remains pending until the terminal confirms it.
//! CDXC:SessionChat 2026-09-08 DECISION:
//! User: effort, Plan mode, Fast mode and Claude permissions are always changeable from chat too; attempt immediately and retain the desired state for retry if delivery cannot succeed.

use crate::{domain::DomainStateError, server::AppState, storage::open_gxserver_database};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::{
    collections::HashMap,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex, OnceLock},
};

static SELECTION_REQUESTED: tokio::sync::Notify = tokio::sync::Notify::const_new();

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SelectionOptions {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fast_mode: Option<String>,
    /// Codex's permission mode, one of `CODEX_PERMISSION_MODES`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permissions: Option<String>,
    /// The Kiro agent a Native Kiro chat runs (its picker's Agent button).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// Internal server-stamped marker: whether an owner device requested the queued mode change
    /// and Codex's queued permissions; false as soon as one of them is another caller's, and absent
    /// on a Terminal chat's mode that Ghostex itself puts back.
    /// Stripped from client input in `read_options` so callers can never forge it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) owner_approved: Option<bool>,
}

impl SelectionOptions {
    pub fn is_empty(&self) -> bool {
        self.mode.is_none()
            && self.fast_mode.is_none()
            && self.permissions.is_none()
            && self.agent.is_none()
    }
}

/// Whether a `mode` value on a Native chat is Codex's Plan collaboration mode (`plan`, or
/// `default` for Plan off) and not one of the Native approval levels.
///
/// CDXC:SessionChat 2026-11-29 DECISION:
/// User (agent GUI picks, item 1): "Plan off must no longer become Ask." A Native Codex chat has two controls that send `mode`: the Mode row's approval level and the Plan mode row, which sends `plan` and `default` as it does for a Codex terminal. Every Native `mode` was read as an approval level, where `default` is an old name for Ask, so turning Plan off put the chat on Ask and turning it on was refused. For a Native Codex chat those two values are now the collaboration mode; the approval levels keep their own names (`ask`, `auto-edits`, `auto`, `full-access`), and phones and desktops that predate this send the same two values, so their Plan row works too.
/// SEE-ALSO: `CodexTurnOptions` in server/src/acp/driver_codex_turn_options.rs.
pub(crate) fn native_codex_plan_mode(provider: &str, is_acp: bool, mode: &str) -> Option<bool> {
    if !is_acp || provider != "codex" {
        return None;
    }
    match mode.trim() {
        "plan" => Some(true),
        "default" => Some(false),
        _ => None,
    }
}

pub(crate) fn read_options(
    provider: &str,
    is_acp: bool,
    params: &Map<String, Value>,
) -> Result<SelectionOptions, DomainStateError> {
    let mut raw_options = params.get("options").cloned().unwrap_or_else(|| json!({}));
    if let Some(obj) = raw_options.as_object_mut() {
        // Never accept client-supplied `ownerApproved`.
        obj.remove("ownerApproved");
    }
    let mut options: SelectionOptions =
        serde_json::from_value(raw_options).map_err(|_| DomainStateError {
            code: "invalidParams",
            message: "Invalid chat option selection.".into(),
        })?;
    options.owner_approved = None;
    if is_acp {
        // CDXC:SessionChat 2026-11-24 WHY: `--permissions` types Codex's own `/permissions` into its terminal, which a Native chat does not have, so on a Native session it answered ok and changed nothing (found testing Native Codex on Linux). A Native chat's permissions are its approval level, so the Codex profile names map onto it (`approve-for-me` is Native's Auto: on-request with auto review), and it then goes through the same owner check as a Mode pick. Read-only has no Native level and is refused.
        if let Some(permissions) = options.permissions.take() {
            let level = match permissions.trim() {
                "ask-for-approval" => "ask",
                "approve-for-me" => "auto",
                "full-access" | "danger-full-access" => "full-access",
                _ => return Err(DomainStateError {
                    code: "invalidParams",
                    message:
                        "This chat takes Ask, Auto-edits, Auto or Full permissions, not Read-only."
                            .into(),
                }),
            };
            if options.mode.is_none() {
                options.mode = Some(level.to_string());
            }
        }
        if let Some(mode) = options.mode.as_deref() {
            if let Some(plan) = native_codex_plan_mode(provider, is_acp, mode) {
                options.mode = Some(if plan { "plan" } else { "default" }.to_string());
            } else {
                let level =
                    crate::acp::AcpApprovalLevel::parse(mode).ok_or_else(|| DomainStateError {
                        code: "invalidParams",
                        message: "That approval level is not available for this agent.".into(),
                    })?;
                options.mode = Some(level.as_str().to_string());
            }
        }
    }
    let valid_mode = is_acp
        || options.mode.as_deref().is_none_or(|mode| match provider {
            "opencode" => !mode.trim().is_empty() && mode.len() <= 160,
            "codex" => matches!(mode, "plan" | "default"),
            "claude" => matches!(mode, "bypass" | "auto" | "manual" | "accept-edits" | "plan"),
            "antigravity" => matches!(mode, "default" | "accept-edits" | "auto" | "plan"),
            // Don't-ask is set only when Command Code starts, so Shift+Tab never reaches it.
            "command-code" => matches!(mode, "default" | "accept-edits" | "plan" | "bypass"),
            _ => false,
        });
    let valid_permissions = options.permissions.as_deref().is_none_or(|value| {
        provider == "codex"
            && crate::session_chat_options::codex_permissions_command(value).is_some()
    });
    let valid_agent = options.agent.as_deref().is_none_or(|agent| {
        is_acp && provider == "kiro" && crate::acp::family_options::is_valid_kiro_agent_name(agent)
    });
    if (options.fast_mode.is_some() && !matches!(provider, "codex" | "claude"))
        || !valid_mode
        || !valid_agent
        || !valid_permissions
        || !options
            .fast_mode
            .as_deref()
            .is_none_or(|value| matches!(value, "on" | "off"))
    {
        return Err(DomainStateError {
            code: "invalidParams",
            message: "That option is not available for this agent.".into(),
        });
    }
    Ok(options)
}

pub(crate) async fn selection_requested() {
    SELECTION_REQUESTED.notified().await;
}

pub(crate) const SCOPE_SESSION: &str = "session";
pub(crate) const SCOPE_DEFAULT: &str = "default";

/// CDXC:Security 2026-11-30 DECISION:
/// User (Q287, asked whether to keep the rule that only your own devices pick Accept edits and Bypass on a Command Code session): "Keep it."
/// CDXC:Security 2026-11-30 WHY:
/// Command Code's Shift+Tab reaches every mode in any session, whatever flags it started with, and `/mode` sets one by name. So a mode pick that asks less, the chat's Shift+Tab key and a chat or queued message that starts with `/mode` are taken from the user's own devices only: when the pick is asked for, again when a queued pick is applied, and on those chat routes. Any caller may pick Default or Plan. Bytes typed straight into the terminal are not held to this, as for every agent.
/// SEE-ALSO: server/src/session_chat_codex_picker_http.rs (the pick's two checks), server/src/server/security_gates.rs (`commandcode_mode_route_refusal`).
pub(crate) fn mode_needs_owner(provider: &str, is_acp: bool, mode: Option<&str>) -> bool {
    !is_acp
        && provider == "command-code"
        && matches!(mode.map(str::trim), Some("accept-edits" | "bypass"))
}

/// What a caller that is not one of the user's own devices is answered (`mode_needs_owner`).
pub(crate) fn owner_only_mode_error() -> DomainStateError {
    DomainStateError {
        code: "forbidden",
        message: "Only your own devices can raise a session's approval level.".to_string(),
    }
}

/// CDXC:SessionChat 2026-09-27 DECISION:
/// User: a chat model pick can apply to this session alone instead of changing the agent's saved default (2026-09-18), and Codex uses its own session choice too (2026-09-27).
/// Claude's `/model` list answers `s` with "for this session only"; Codex 0.157 added `s session` to its reasoning lists, answered with "for this conversation". This supersedes Claude-only session picks, from when confirming Codex's picker always rewrote `model` and `model_reasoning_effort` in `~/.codex/config.toml`; an older Codex refuses the session pick instead of saving the default.
/// An absent scope stays `default`, so a client that predates the field keeps its old behaviour.
/// SEE-ALSO: server/src/session_chat_codex_picker_http.rs drives both scopes, packages/shared/session-chat-agents.ts carries the wire type.
pub(crate) fn read_scope(
    provider: &str,
    params: &Map<String, Value>,
) -> Result<String, DomainStateError> {
    let scope = params
        .get("scope")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(SCOPE_DEFAULT);
    if provider == "opencode" && matches!(scope, SCOPE_DEFAULT | SCOPE_SESSION) {
        return Ok(scope.to_string());
    }
    if scope == SCOPE_DEFAULT {
        return Ok(SCOPE_DEFAULT.to_string());
    }
    if scope != SCOPE_SESSION {
        return Err(DomainStateError {
            code: "invalidParams",
            message: "A model selection scope is either session or default.".into(),
        });
    }
    if !matches!(provider, "claude" | "codex") {
        return Err(DomainStateError {
            code: "invalidParams",
            message: "This agent's model picker always saves the choice as its default.".into(),
        });
    }
    Ok(SCOPE_SESSION.to_string())
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingModelSelection {
    pub id: String,
    pub model: String,
    pub effort: String,
    pub options: SelectionOptions,
    /// Always serialized so a client can tell a scope-aware daemon from one that dropped the field.
    pub scope: String,
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
    #[serde(skip)]
    pub retry_at: i64,
    /// Epoch milliseconds when this selection first failed a retryable attempt, persisted so the
    /// 30-second limit holds across gxserver restarts. Zero until the first failure.
    #[serde(skip)]
    pub failing_since: i64,
}

impl PendingModelSelection {
    /// Only a session model and effort can both be proved from Codex's live footer.
    /// Default persistence, mode and permission changes require their own confirmations.
    pub(crate) fn can_confirm_from_codex(&self, session: &Value) -> bool {
        self.state == "failed"
            && self.scope == SCOPE_SESSION
            && self.options.is_empty()
            && !self.model.is_empty()
            && !self.effort.is_empty()
            && !crate::acp::session_is_acp(session)
            && crate::session_chat_follower::session_chat_agent_for_session(session).as_deref()
                == Some("codex")
            && crate::presentation::effective_lifecycle_state(session) == "running"
    }
}

pub type ModelSelectionSender = Arc<
    dyn Fn(String, String, PendingModelSelection) -> Pin<Box<dyn Future<Output = ()> + Send>>
        + Send
        + Sync,
>;

fn storage_error(error: impl std::fmt::Display) -> DomainStateError {
    DomainStateError {
        code: "internalError",
        message: error.to_string(),
    }
}

pub fn read_pending(
    db: &Connection,
    project: &str,
    session: &str,
) -> Option<PendingModelSelection> {
    read_pending_checked(db, project, session).ok().flatten()
}

/// A move must distinguish no pick from a pick it couldn't read.
pub(crate) fn read_pending_checked(
    db: &Connection,
    project: &str,
    session: &str,
) -> rusqlite::Result<Option<PendingModelSelection>> {
    db.query_row(
        "SELECT selectionId, model, effort, state, errorMessage, retryAt, options, scope, failingSince FROM session_chat_model_selections WHERE projectId = ?1 AND sessionId = ?2",
        params![project, session],
        |row| {
            Ok(PendingModelSelection {
                id: row.get(0)?,
                model: row.get(1)?,
                effort: row.get(2)?,
                state: row.get(3)?,
                error_message: row.get(4)?,
                retry_at: row.get(5)?,
                options: serde_json::from_str(&row.get::<_, String>(6)?).map_err(|error| {
                    rusqlite::Error::FromSqlConversionFailure(
                        6,
                        rusqlite::types::Type::Text,
                        Box::new(error),
                    )
                })?,
                scope: row.get(7)?,
                failing_since: row.get(8)?,
            })
        },
    )
    .optional()
}

/// Resets `failingSince` for a selection held behind a legitimately running turn (Codex / Command
/// Code) so the turn's duration does not consume the 30-second failure limit.
pub(crate) fn reset_failing_since(
    db: &Connection,
    project: &str,
    session: &str,
    selection_id: &str,
) {
    let _ = db.execute(
        "UPDATE session_chat_model_selections SET failingSince = 0 WHERE projectId = ?1 AND sessionId = ?2 AND selectionId = ?3 AND failingSince != 0",
        params![project, session, selection_id],
    );
}

/// Read the session's pending or failed model selection, if any.
pub(crate) fn read_pending_for_state(
    state: &AppState,
    project: &str,
    session: &str,
) -> Option<PendingModelSelection> {
    let db = open_gxserver_database(&state.paths).ok()?;
    read_pending(&db, project, session)
}

/// Whether a model or option change is waiting, applying or failed for this session; a new chat
/// message then waits behind it.
pub(crate) fn has_pending_selection(state: &AppState, project: &str, session: &str) -> bool {
    read_pending_for_state(state, project, session).is_some()
}

/// Delete a `state = 'failed'` pending selection row (leaving any active `queued`/`applying` row
/// untouched), clear its failure alert, and broadcast updated queue state. Returns `true` when a
/// failed row was cleared.
pub(crate) fn clear_failed_selection(state: &AppState, project: &str, session: &str) -> bool {
    clear_failed_selection_if(state, project, session, |_, _| true)
}

/// Check the selection under the same write reservation that retires it. A later pick may have
/// replaced the failed one while we were waiting for the terminal.
pub(crate) fn clear_failed_selection_if(
    state: &AppState,
    project: &str,
    session: &str,
    confirm: impl FnOnce(&Connection, &PendingModelSelection) -> bool,
) -> bool {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return false;
    };
    let cleared = rusqlite::Transaction::new_unchecked(&db, rusqlite::TransactionBehavior::Immediate)
        .ok()
        .and_then(|tx| {
            let existing = read_pending(&tx, project, session)?;
            if existing.state != "failed" || !confirm(&tx, &existing) {
                return None;
            }
            let count = tx
                .execute(
                    "DELETE FROM session_chat_model_selections WHERE projectId = ?1 AND sessionId = ?2 AND selectionId = ?3 AND state = 'failed'",
                    params![project, session, existing.id],
                )
                .ok()?;
            if count == 0 {
                return None;
            }
            crate::session_chat_queue::bump_queue_version(&tx, project, session).ok()?;
            tx.commit().ok()?;
            Some(existing.id)
        });
    let Some(selection_id) = cleared else {
        return false;
    };
    forget_busy_run(&selection_id);
    crate::session_chat_model_selection_alert::clear_model_selection_failure(
        state, project, session,
    );
    crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(state, project, session);
    true
}

/// The published catalog can grow without rebuilding gxserver; the terminal is the authority on availability.
pub(crate) fn validate_selection(
    provider: &str,
    model: &str,
    effort: &str,
) -> Result<(), DomainStateError> {
    let token = |value: &str| {
        !value.is_empty()
            && value.len() <= 160
            && value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-._[]():/@+".contains(&byte))
    };
    if (!matches!(
        provider,
        "codex"
            | "claude"
            | "cursor"
            | "grok"
            | "antigravity"
            | "opencode"
            | "hermes"
            | "pi"
            | "omp"
            | "empryo"
            | "dsh"
            | "kiro"
            | "fx"
            | "muse"
            | "command-code"
    ) && !crate::acp::local_command::is_local_family(provider))
        || !token(model)
        || (!effort.is_empty() && !token(effort))
    {
        return Err(DomainStateError {
            code: "invalidParams",
            message: "A valid model and effort are required for this agent.".into(),
        });
    }
    Ok(())
}

/// Drops the session's queued, applying or failed model pick when a draft switches agent: it was
/// made for the agent being replaced (CDXC:SessionChat 2026-10-24 at `foreign_model_refusal`), and
/// the switch carries a pick for the new agent on its launch line.
pub(crate) fn discard_for_agent_switch(db: &Connection, project: &str, session: &str) {
    if let Some(pending) = read_pending(db, project, session) {
        forget_busy_run(&pending.id);
    }
    if db
        .execute(
            "DELETE FROM session_chat_model_selections WHERE projectId = ?1 AND sessionId = ?2",
            params![project, session],
        )
        .is_ok_and(|count| count > 0)
    {
        let _ = crate::session_chat_queue::bump_queue_version(db, project, session);
    }
}

/// The agents that run only their own vendor's models, with the name chat uses for them.
const FIRST_PARTY_AGENTS: [(&str, &str); 2] = [("claude", "Claude Code"), ("codex", "Codex")];

/// CDXC:SessionChat 2026-10-24 WHY:
/// A model is only sent to the agent it belongs to. A Codex pick queued while a new chat was still a Codex draft stayed queued when the draft switched to Claude Code, and `/model gpt-6.1-sol` was typed into Claude three times ("Model 'gpt-6.1-sol' not found", GitHub #290). The switch now drops the old agent's pick (agents/drafts.rs), and a pick the catalog lists for the other first-party agent but not for this one is refused before anything is typed. Agents that run several vendors' models (Cursor, Antigravity) are never refused here.
/// Returns the message to refuse with.
pub(crate) fn foreign_model_refusal(provider: &str, model: &str) -> Option<String> {
    foreign_model_owner(provider, model, |agent, model| {
        crate::agent_model_catalog::catalog_model(agent, model).is_some()
    })
}

fn foreign_model_owner(
    provider: &str,
    model: &str,
    listed: impl Fn(&str, &str) -> bool,
) -> Option<String> {
    let (_, agent_name) = FIRST_PARTY_AGENTS
        .iter()
        .find(|(agent, _)| *agent == provider)?;
    if model.is_empty() || listed(provider, model) {
        return None;
    }
    let (_, owner_name) = FIRST_PARTY_AGENTS
        .iter()
        .find(|(agent, _)| *agent != provider && listed(agent, model))?;
    Some(format!(
        "{model} is a {owner_name} model, so it was not sent to {agent_name}. Pick a {agent_name} model, or pick {model} again to move this chat to {owner_name}."
    ))
}

pub(crate) fn enqueue(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    enqueue_selection(state, params, false, true)
}

pub(crate) fn enqueue_for_caller(
    state: &AppState,
    params: &Map<String, Value>,
    is_user_device: bool,
) -> Result<Value, DomainStateError> {
    enqueue_selection(state, params, false, is_user_device)
}

/// Queues a change Ghostex makes on its own, unless a pick is already waiting or applying: the
/// user's own pick always wins, and a pick the user makes afterwards replaces this one.
pub(crate) fn enqueue_unless_pending(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    enqueue_selection(state, params, true, true)
}

fn enqueue_selection(
    state: &AppState,
    params: &Map<String, Value>,
    unless_pending: bool,
    is_user_device: bool,
) -> Result<Value, DomainStateError> {
    let project = params
        .get("projectId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    let session_id = params
        .get("sessionId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    if project.is_empty() || session_id.is_empty() {
        return Err(DomainStateError {
            code: "invalidParams",
            message: "A project and session are required.".into(),
        });
    }
    let db = open_gxserver_database(&state.paths).map_err(storage_error)?;
    let repository = crate::domain::DomainRepository::new(&db, &state.metadata.server_id);
    let session = repository
        .get_session(project, session_id)?
        .ok_or_else(|| DomainStateError {
            code: "notFound",
            message: "The session no longer exists.".into(),
        })?;
    let provider = crate::acp::session_acp_family(&session)
        .or_else(|| crate::session_chat_follower::session_chat_agent_for_session(&session))
        .unwrap_or_default();
    let model = params
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let effort = params
        .get("effort")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let is_acp = crate::acp::session_is_acp(&session);
    let incoming_options = read_options(&provider, is_acp, params)?;
    let scope = read_scope(&provider, params)?;
    if params
        .get("scope")
        .and_then(Value::as_str)
        .is_some_and(|s| s.trim() == SCOPE_SESSION)
        && model.is_empty()
    {
        return Err(DomainStateError {
            code: "invalidParams",
            message: "A session-only change needs the model to apply in this session.".into(),
        });
    }
    if !model.is_empty() || incoming_options.is_empty() {
        validate_selection(&provider, model, effort)?;
    } else if (!is_acp
        && !matches!(
            provider.as_str(),
            "codex" | "claude" | "opencode" | "antigravity" | "command-code"
        ))
        || !effort.is_empty()
    {
        return Err(DomainStateError {
            code: "invalidParams",
            message: "An effort change requires its model.".into(),
        });
    }
    if let Some(refusal) = foreign_model_refusal(&provider, model) {
        return Err(crate::session_chat_codex_picker::unsupported_selection(
            refusal,
        ));
    }
    // Merge under the write lock so independent controls cannot overwrite each other's pending choice.
    let transaction =
        rusqlite::Transaction::new_unchecked(&db, rusqlite::TransactionBehavior::Immediate)
            .map_err(storage_error)?;
    // CDXC:SessionChat 2026-09-29 WHY:
    // A failed change never reached the agent and never will, so a new pick replaces it instead of
    // merging into it: inheriting a Fast mode the account cannot turn on made every later Mode or
    // model pick fail on that toggle again, and the pick itself was never applied.
    let previous =
        read_pending(&transaction, project, session_id).filter(|pending| pending.state != "failed");
    if unless_pending && previous.is_some() {
        return Ok(json!({ "ok": true, "queued": false, "skipped": "pendingSelection" }));
    }
    let model = if model.is_empty() {
        previous
            .as_ref()
            .map_or("", |pending| pending.model.as_str())
    } else {
        model
    };
    let effort = if params
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .is_empty()
    {
        previous
            .as_ref()
            .map_or("", |pending| pending.effort.as_str())
    } else {
        effort
    };
    let mut options = previous
        .as_ref()
        .map(|pending| pending.options.clone())
        .unwrap_or_default();
    if incoming_options.mode.is_some() || incoming_options.permissions.is_some() {
        // A part of an earlier pick that stays keeps who asked for it.
        let stays = (options.mode.is_some() && incoming_options.mode.is_none())
            || (options.permissions.is_some() && incoming_options.permissions.is_none());
        options.owner_approved = (is_acp || !unless_pending)
            .then_some(is_user_device && (!stays || options.owner_approved == Some(true)));
    }
    if incoming_options.mode.is_some() {
        options.mode = incoming_options.mode;
    }
    if incoming_options.permissions.is_some() {
        options.permissions = incoming_options.permissions;
    }
    if incoming_options.fast_mode.is_some() {
        options.fast_mode = incoming_options.fast_mode;
    }
    if incoming_options.agent.is_some() {
        options.agent = incoming_options.agent;
    }
    // CDXC:SessionChat 2026-09-19 WHY:
    // Only a request that names a model carries a scope of its own; an absent one means `default`
    // even while a session-only pick is pending, so an older client keeps its old behaviour. An
    // options-only change keeps the pending model choice's scope so it cannot turn a session-only
    // pick into a default one, and with no pending choice it is `default`: a session-only row without
    // a model would be refused by the driver and retried every five seconds forever.
    let replaces_model = !params
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .is_empty();
    let scope = if replaces_model {
        scope
    } else {
        previous
            .as_ref()
            .map_or(SCOPE_DEFAULT, |pending| pending.scope.as_str())
            .to_string()
    };
    let id = uuid::Uuid::new_v4().to_string();
    transaction.execute(
        "INSERT INTO session_chat_model_selections (projectId, sessionId, selectionId, model, effort, state, retryAt, options, scope, failingSince) VALUES (?1, ?2, ?3, ?4, ?5, 'queued', 0, ?6, ?7, 0) ON CONFLICT(projectId, sessionId) DO UPDATE SET selectionId = excluded.selectionId, model = excluded.model, effort = excluded.effort, options = excluded.options, scope = excluded.scope, state = 'queued', errorMessage = NULL, retryAt = 0, failingSince = 0",
        params![project, session_id, id, model, effort, serde_json::to_string(&options).map_err(storage_error)?, scope],
    ).map_err(storage_error)?;
    crate::session_chat_queue::bump_queue_version(&transaction, project, session_id)?;
    // The model may need a connected host, but a stopped chat needs its Ask to start one.
    let keep_ask = !unless_pending
        && is_acp
        && options.mode.as_deref() == Some("ask")
        && crate::acp::channel::live(project, session_id, "send").is_none()
        && !crate::agents::draft_agent_switch_in_progress(project, session_id);
    if keep_ask {
        crate::acp::channel::save_approval_level(
            &repository,
            project,
            session_id,
            crate::acp::AcpApprovalLevel::Ask,
            true,
        )?;
    }
    transaction.commit().map_err(storage_error)?;
    if keep_ask {
        crate::acp::channel::invalidate_channel_state(project, session_id);
    }
    if let Some(previous) = previous.as_ref() {
        forget_busy_run(&previous.id);
    }
    // A new pick is a new attempt; a failure it meets marks the session again.
    crate::session_chat_model_selection_alert::clear_model_selection_failure(
        state, project, session_id,
    );
    if replaces_model {
        crate::accounts::quota_wait::clear_for_session(state, project, session_id);
    }
    let pending = read_pending(&db, project, session_id);
    crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
        state, project, session_id,
    );
    SELECTION_REQUESTED.notify_one();
    Ok(
        json!({ "ok": true, "model": model, "effort": effort, "scope": scope, "queued": true, "pendingModelSelection": pending }),
    )
}

/// Saves Ask just picked in a Terminal chat as that chat's own level, so it wakes and switches with
/// it. Another level is not saved: picked by the user it takes a saved Ask away, so the chat follows
/// its agent, project and computer again; anyone else's leaves the Ask alone. A mode changed with a
/// key inside the terminal is the agent's own and isn't seen here.
pub(crate) async fn keep_picked_level(
    state: &AppState,
    params: &Map<String, Value>,
    is_user_device: bool,
) {
    let id = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_string()
    };
    let (project_id, session_id) = (id("projectId"), id("sessionId"));
    let asks = (|| {
        let db = open_gxserver_database(&state.paths).ok()?;
        let session = crate::domain::DomainRepository::new(&db, &state.metadata.server_id)
            .get_session(&project_id, &session_id)
            .ok()
            .flatten()?;
        if crate::acp::session_is_acp(&session) {
            return None;
        }
        let provider = crate::session_chat_follower::session_chat_agent_for_session(&session)?;
        let options = read_options(&provider, false, params).ok()?;
        crate::acp::approval::terminal_pick_asks(
            &provider,
            options.mode.as_deref(),
            options.permissions.as_deref(),
        )
    })();
    let saved = match asks {
        Some(true) => {
            let ask = crate::acp::AcpApprovalLevel::Ask;
            crate::acp::channel::persist_approval_level(state, &project_id, &session_id, ask, true)
                .await
        }
        Some(false) if is_user_device => {
            crate::acp::channel::let_terminal_follow_again(state, &project_id, &session_id).await
        }
        _ => return,
    };
    if let Err(error) = saved {
        crate::acp::channel::log(
            crate::logging::LogLevel::Warn,
            "sessionChatPickedLevelNotSaved",
            json!({ "projectId": project_id, "sessionId": session_id, "error": error.message }),
        );
    }
}

/// CDXC:SessionChat 2026-10-17 WHY:
/// A pick whose command was typed but never confirmed on screen (a timeout) is retried only this many times before it counts as failed. One footer the reader could not parse (omp 18.11's compact model segment) retyped `/switch` every ~12s for over 13 minutes; only closing the session ended it. A busy agent (a dialog in front of its input box) is not counted here; it is paced instead (`busy_retry`).
const MAX_UNCONFIRMED_ATTEMPTS: u32 = 3;

/// CDXC:SessionChat 2026-11-18 WHY:
/// GitHub #666: `agentBusy` (a turn running, a dialog in front of the input box) was never counted, so a pick retried every 5 seconds for as long as the agent stayed busy, a day for one session, and each try cost screen captures, three database writes and two broadcasts that redraw every app window. A busy pick now waits twice as long after each busy answer, from 5 seconds up to a minute, and after 30 minutes of busy time tries only every 5 minutes. It never fails for being busy: a failed pick holds every later message until the user picks again (the 2026-09-27 decision in session_chat_model_selection_alert.rs), and a pick left behind a permission prompt while the user is away, or Ghostex's own plan-mode restore, would then hold their next message. Busy time counts only the waits the pick planned (plus one retry of slack), so a computer asleep or a stalled queue does not add to it; a session that sleeps answers `sessionNotRunning`, which ends the run. While a message waits behind the pick (a queued chat message, or a new coordinator's first message waiting for its box), the pick keeps the 5-second pace for its first 30 minutes of busy time, and the queue cuts a longer wait short as soon as one arrives (`BUSY_WAIT_SHORTCUT_MS`), so the message waits at most about 7.5 seconds for the next try instead of 5. After that it is tried every minute while a queued chat message waits, which bounds how long that message waits once the agent is free, and every 5 minutes otherwise, including when only a coordinator's unstarted first message waits: that one can stay waiting behind a startup dialog for good, and kept the pick at 5 seconds for ever. A dialog or a running turn is the only busy answer; a state that waiting cannot change has its own codes and limit (`UNAPPLIABLE_LIMIT_MS`).
/// The usual wait before a failed pick is tried again, and a busy pick's first wait.
pub(crate) const RETRY_MS: i64 = 5_000;
const BUSY_RETRY_MAX_MS: i64 = 60_000;
const BUSY_SLOW_AFTER_MS: i64 = 30 * 60_000;
const BUSY_RETRY_SLOW_MS: i64 = 5 * 60_000;
/// A pick waiting longer than this is in a busy back-off: midway between `RETRY_MS` and the first
/// doubled wait, so a usual 5-second retry is never taken for one on a late queue tick.
pub(crate) const BUSY_WAIT_SHORTCUT_MS: i64 = RETRY_MS * 3 / 2;

/// One pick's current run of busy answers.
struct BusyRun {
    busy_ms: i64,
    last_ms: i64,
    last_wait_ms: i64,
    count: u32,
    /// The last busy answer was Codex's running turn (`TURN_RUNNING_CODE`).
    turn_running: bool,
    /// The queue already ended a wait early since it last saw the session working
    /// (`busy_wait_ends_early`).
    woke_early: bool,
}

fn busy_runs() -> &'static Mutex<HashMap<String, BusyRun>> {
    static RUNS: OnceLock<Mutex<HashMap<String, BusyRun>>> = OnceLock::new();
    RUNS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Ends a pick's busy run: it was applied, failed, replaced or discarded.
fn forget_busy_run(selection_id: &str) {
    if let Ok(mut runs) = busy_runs().lock() {
        runs.remove(selection_id);
    }
}

/// Once a pick has been busy for `BUSY_SLOW_AFTER_MS`, a wait longer than this ends early for a
/// queued chat message: above the minute such a pick waits while one is queued, as
/// `BUSY_WAIT_SHORTCUT_MS` is above the 5-second retry, so a queue pass never retries at once.
const BUSY_SLOW_SHORTCUT_MS: i64 = BUSY_RETRY_MAX_MS * 3 / 2;

/// Whether a message behind this busy pick ends its remaining wait (`wait_ms`) early. At first any
/// message does, past `BUSY_WAIT_SHORTCUT_MS`. Once the pick has been busy for `BUSY_SLOW_AFTER_MS`
/// only a queued chat message does, past `BUSY_SLOW_SHORTCUT_MS`: one arriving during a 5-minute
/// wait ends it once, and the pick is then tried every minute while it waits (`busy_retry`). A
/// coordinator's unstarted first message keeps the 5-minute pace.
///
/// A pick that met Codex's running turn is tried again once when the session stops working
/// (`agent_working`, `agent_turn_running`), so the message behind it is not held for the rest of a
/// long wait after the turn ends; the screen's own check still decides, and a pick that meets the
/// row again keeps its usual back-off until the session has been seen working again.
pub(crate) fn busy_wait_ends_early(
    selection_id: &str,
    snapshot: &crate::session_chat_queue::SessionChatQueueSnapshot,
    wait_ms: i64,
    agent_working: bool,
) -> bool {
    if agent_working {
        saw_agent_working(selection_id);
    }
    let (slow, turn_ended) = busy_runs().lock().map_or((false, false), |mut runs| {
        runs.get_mut(selection_id).map_or((false, false), |run| {
            let turn_ended = run.turn_running && !agent_working && !run.woke_early;
            run.woke_early |= turn_ended;
            (run.busy_ms >= BUSY_SLOW_AFTER_MS, turn_ended)
        })
    });
    if turn_ended {
        return true;
    }
    let waiting = waiting_behind(snapshot);
    if slow {
        waiting.chat_message && wait_ms > BUSY_SLOW_SHORTCUT_MS
    } else {
        (waiting.chat_message || waiting.first_message) && wait_ms > BUSY_WAIT_SHORTCUT_MS
    }
}

/// The queue saw the session working: the next stop may end this pick's wait early again.
pub(crate) fn saw_agent_working(selection_id: &str) {
    if let Ok(mut runs) = busy_runs().lock() {
        if let Some(run) = runs.get_mut(selection_id) {
            run.woke_early = false;
        }
    }
}

/// Whether the session's own agent is in a turn: its stored activity is working, and not only
/// through background work left running after its turn ended (`is_background_only_working`), or
/// it is compacting. Not `presentation_activity`, which also says working while subagents outlive
/// the lead's turn: the lead takes a pick then.
pub(crate) fn agent_turn_running(session: &Value, generated_at: &str) -> bool {
    if crate::presentation::effective_lifecycle_state(session) != "running" {
        return false;
    }
    if crate::session_chat_compacting::session_chat_compacting_detected_at(session).is_some() {
        return true;
    }
    let generated_at_ms = crate::session_status::parse_iso_ms(generated_at)
        .unwrap_or_else(|| chrono::Utc::now().timestamp_millis());
    let activity = crate::session_status::effective_agent_activity_value(
        session.pointer("/runtimeSettings/agentActivity"),
        "idle",
        generated_at_ms,
    );
    activity.get("activity").and_then(Value::as_str) == Some("working")
        && !crate::session_status::is_background_only_working(Some(&activity))
}

/// Whether `selection` changes the model of a Native chat that has no host connected, so it can
/// only apply once the host is up again: the queue then treats the chat like any Native chat
/// without a host (scheduler.rs), which starts the host or shows why it can't start. A new chat
/// that is switching agent keeps the pick's own wait (`hold_for_agent_switch`).
pub(crate) fn waits_for_native_host(
    project_id: &str,
    session_id: &str,
    session: &Value,
    selection: &PendingModelSelection,
) -> bool {
    (!selection.model.is_empty() || !selection.effort.is_empty())
        && crate::acp::session_is_acp(session)
        && crate::acp::channel::live(project_id, session_id, "send").is_none()
        && !crate::agents::draft_agent_switch_in_progress(project_id, session_id)
}

/// A dialog in front of the input box or a running turn (`agentBusy`), or Codex's running turn
/// (`TURN_RUNNING_CODE`): waiting clears both.
fn is_busy(error: &DomainStateError) -> bool {
    error.code == "agentBusy" || error.code == crate::session_chat_codex_picker::TURN_RUNNING_CODE
}

/// Notes this failure and answers how long a busy pick waits before its next try (`None` when the
/// failure is not a busy one). `waiting`: what waits behind the pick.
fn busy_retry(
    selection_id: &str,
    error: &DomainStateError,
    now_ms: i64,
    waiting: Waiting,
) -> Option<i64> {
    let Ok(mut runs) = busy_runs().lock() else {
        return None;
    };
    if !is_busy(error) {
        runs.remove(selection_id);
        return None;
    }
    let run = runs.entry(selection_id.to_string()).or_insert(BusyRun {
        busy_ms: 0,
        last_ms: now_ms,
        last_wait_ms: 0,
        count: 0,
        turn_running: false,
        woke_early: false,
    });
    run.turn_running = error.code == crate::session_chat_codex_picker::TURN_RUNNING_CODE;
    run.busy_ms += (now_ms - run.last_ms).clamp(0, run.last_wait_ms + RETRY_MS);
    run.last_ms = now_ms;
    run.count += 1;
    let wait = if run.busy_ms >= BUSY_SLOW_AFTER_MS {
        // A chat message behind a pick busy this long waits at most a minute once the agent is
        // free; an unstarted coordinator's first message can wait behind a startup dialog for
        // good, so it does not speed the pick up.
        if waiting.chat_message {
            BUSY_RETRY_MAX_MS
        } else {
            BUSY_RETRY_SLOW_MS
        }
    } else if waiting.chat_message || waiting.first_message {
        RETRY_MS
    } else {
        (RETRY_MS << (run.count - 1).min(8)).min(BUSY_RETRY_MAX_MS)
    };
    run.last_wait_ms = wait;
    Some(wait)
}

/// What waits behind the session's pending pick: a queued chat message, and a new coordinator's
/// first message waiting for its box (session_chat_first_message.rs holds it while a pick is
/// pending).
#[derive(Clone, Copy, Debug, Default)]
struct Waiting {
    chat_message: bool,
    first_message: bool,
}

fn waiting_behind(snapshot: &crate::session_chat_queue::SessionChatQueueSnapshot) -> Waiting {
    Waiting {
        chat_message: snapshot.deliverable_head().is_some(),
        first_message: snapshot
            .first_message
            .as_ref()
            .is_some_and(|message| message.state == crate::session_chat_first_message::WAITING),
    }
}

/// Whether a pick that started failing at `failing_since` has reached the 30-second limit by
/// `now_ms`.
pub(crate) fn failure_deadline_reached(failing_since: i64, now_ms: i64) -> bool {
    failing_since > 0
        && now_ms.saturating_sub(failing_since)
            >= crate::session_chat_model_selection_alert::STUCK_AFTER_MS
}

/// Whether `error` is a final refusal that retrying cannot solve on its own.
fn is_immediate_final_error(error: &DomainStateError) -> bool {
    matches!(
        error.code,
        crate::session_chat_codex_picker::UNSUPPORTED_SELECTION_CODE
            | "forbidden"
            | "invalidParams"
            | "unsupportedAgent"
            | "notFound"
    ) || crate::session_chat_model_selection_errors::is_permanent_error_message(&error.message)
}

/// The names each pick has tried after Claude refused one, so a refused name is never typed again.
fn tried_model_forms() -> &'static Mutex<HashMap<String, Vec<String>>> {
    static TRIED: OnceLock<Mutex<HashMap<String, Vec<String>>>> = OnceLock::new();
    TRIED.get_or_init(|| Mutex::new(HashMap::new()))
}

/// CDXC:SessionChat 2026-11-13 DECISION:
/// The coordinator, for the user (G7zwb typed `/model claude-opus` nine times): when Claude
/// refuses a model name, Ghostex tries the next valid form of it once (Claude's alias, then the full
/// id), and when that is refused too it stops, leaves the session on its model, and the failure
/// shows in the chat. The forms of `claude-opus` or `opus[1m]` are `opus`, then the full id of the
/// catalog's current Opus (`claude-opus-5-5`); a full id with a version has no other form.
fn next_model_form(selection_id: &str, model: &str) -> Option<String> {
    let mut tried = tried_model_forms().lock().ok()?;
    let names = tried.entry(selection_id.to_string()).or_default();
    if !names.iter().any(|name| name == model) {
        names.push(model.to_string());
    }
    let next = claude_model_forms(model)
        .into_iter()
        .find(|form| !names.contains(form))?;
    names.push(next.clone());
    Some(next)
}

/// Claude's other names for `model`, in the order to try them: its alias, then its full id.
fn claude_model_forms(model: &str) -> Vec<String> {
    let base = model.strip_suffix("[1m]").unwrap_or(model);
    let family = base.strip_prefix("claude-").unwrap_or(base);
    if family.is_empty() || !family.chars().all(|c| c.is_ascii_alphabetic()) {
        return Vec::new();
    }
    let mut forms = vec![family.to_string()];
    // The full id of the catalog's current row of that family ("Opus 5.5" => claude-opus-5-5).
    if let Some(label) = crate::agent_model_catalog::catalog_agent("claude")
        .and_then(|agent| agent.get("models").and_then(Value::as_array).cloned())
        .into_iter()
        .flatten()
        .filter(|row| row.get("group").is_none())
        .filter_map(|row| row.get("label").and_then(Value::as_str).map(str::to_string))
        .find(|label| {
            label
                .to_ascii_lowercase()
                .strip_prefix(family)
                .is_some_and(|rest| rest.starts_with(' '))
        })
    {
        forms.push(format!(
            "claude-{}",
            label
                .to_ascii_lowercase()
                .replace(' ', "-")
                .replace('.', "-")
        ));
    }
    forms.retain(|form| form != model);
    forms
}

fn unconfirmed_attempts() -> &'static Mutex<HashMap<String, u32>> {
    static ATTEMPTS: OnceLock<Mutex<HashMap<String, u32>>> = OnceLock::new();
    ATTEMPTS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Counts an unconfirmed attempt and answers whether the pick has now used them all.
///
/// CDXC:SessionChat 2026-12-15 WHY: GitHub #1596's log showed six timeouts with no way to tell
/// which belonged to which try or pick. Each unconfirmed try now logs its number with the pick it
/// belongs to (`sessionChatModelSelectionUnconfirmed` in gxserver.jsonl), next to the picker's own
/// step and screen lines.
fn unconfirmed_attempts_exhausted(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    pending: &PendingModelSelection,
    error: &DomainStateError,
) -> bool {
    let Ok(mut attempts) = unconfirmed_attempts().lock() else {
        return false;
    };
    if error.code != "timeout" {
        return false;
    }
    let count = attempts.entry(pending.id.clone()).or_insert(0);
    *count += 1;
    let _ = state.logger.log(crate::logging::GxserverLogInput {
        level: crate::logging::LogLevel::Warn,
        event: "sessionChatModelSelectionUnconfirmed".into(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error: Some(error.message.clone()),
        details: Some(json!({
            "projectId": project_id,
            "sessionId": session_id,
            "selectionId": pending.id,
            "model": pending.model,
            "effort": pending.effort,
            "scope": pending.scope,
            "attempt": *count,
            "maxAttempts": MAX_UNCONFIRMED_ATTEMPTS,
        })),
    });
    *count >= MAX_UNCONFIRMED_ATTEMPTS
}

/// Whether a change ended only because the agent's own mode cycle leaves the mode out. A change
/// that failed any other way, or was given up on after retries, is not this case.
fn mode_was_refused(error: &DomainStateError) -> bool {
    error.code == crate::session_chat_codex_picker::UNSUPPORTED_SELECTION_CODE
        && crate::session_chat_mode_availability::is_refusal(&error.message)
}

/// How soon a pick held for a new chat's agent switch is looked at again.
const AGENT_SWITCH_HOLD_MS: i64 = 500;

/// CDXC:Drafts 2026-11-30 WHY: While a new chat switches agent (`agents::DraftAgentSwitch`, up until the new agent's launch is written), the old agent's Native host can still be connected, and a pick for the new agent would reach it. `acp::channel::set_model` tells hosts of another family apart, but not two agents of one family (OpenCode to OpenCode (work)), so a pick waits here, still queued, until the switch is over.
fn hold_for_agent_switch(state: &AppState, project: &str, session: &str, id: &str) -> bool {
    if !crate::agents::draft_agent_switch_in_progress(project, session) {
        return false;
    }
    if let Ok(db) = open_gxserver_database(&state.paths) {
        let _ = db.execute(
            "UPDATE session_chat_model_selections SET retryAt = ?4 WHERE projectId = ?1 AND sessionId = ?2 AND selectionId = ?3 AND state = 'queued'",
            params![
                project,
                session,
                id,
                chrono::Utc::now().timestamp_millis() + AGENT_SWITCH_HOLD_MS
            ],
        );
    }
    true
}

pub(crate) fn sender(state: &Arc<AppState>) -> ModelSelectionSender {
    let state = state.clone();
    Arc::new(move |project, session, pending| {
        let state = state.clone();
        Box::pin(async move {
            if hold_for_agent_switch(&state, &project, &session, &pending.id) {
                return;
            }
            if pending.state == "failed" {
                // A held prompt can request a fresh observation. Never replay a failed picker.
                let ids = json!({ "projectId": project, "sessionId": session });
                if let Ok(target) = crate::session_chat_send::resolve_session_chat_send_target(
                    &state,
                    ids.as_object().unwrap(),
                    "selectSessionChatModel",
                ) {
                    crate::session_chat_codex_picker::confirm_failed_pick(
                        &state, &target, &pending,
                    )
                    .await;
                }
                return;
            }
            let claimed = open_gxserver_database(&state.paths)
                .ok()
                .and_then(|db| {
                    let tx = rusqlite::Transaction::new_unchecked(
                        &db,
                        rusqlite::TransactionBehavior::Immediate,
                    )
                    .ok()?;
                    // Keep any recorded `errorMessage` and `failingSince` while trying so a crash
                    // or restart mid-attempt never loses the 30-second failure clock.
                    let count = tx
                        .execute(
                            "UPDATE session_chat_model_selections SET state = 'applying' WHERE projectId = ?1 AND sessionId = ?2 AND selectionId = ?3 AND state != 'failed'",
                            params![project, session, pending.id],
                        )
                        .ok()?;
                    if count > 0
                        && crate::session_chat_queue::bump_queue_version(&tx, &project, &session)
                            .is_err()
                    {
                        return None;
                    }
                    tx.commit().ok()?;
                    Some(count)
                })
                .is_some_and(|count| count > 0);
            if !claimed {
                return;
            }
            crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
                &state, &project, &session,
            );
            let attempt_started_ms = chrono::Utc::now().timestamp_millis();
            let params = json!({ "projectId": project, "sessionId": session, "model": pending.model, "effort": pending.effort, "options": pending.options, "scope": pending.scope });
            // A new coordinator's first message waiting in the agent's box is taken out while the
            // agent's picker runs and typed back after it (Q3951, session_chat_first_message.rs).
            let first_message = crate::session_chat_first_message::lift_for_model_change(
                &state, &project, &session,
            )
            .await;
            let owner_approved = pending.options.owner_approved.unwrap_or(false);
            let result = crate::session_chat_codex_picker::select_session_chat_model(
                &state,
                params.as_object().unwrap(),
                owner_approved,
            )
            .await;
            if result.is_ok() && pending.options.owner_approved.is_some() {
                keep_picked_level(&state, params.as_object().unwrap(), owner_approved).await;
            }
            if let Some(guard) = first_message {
                crate::session_chat_first_message::put_back(&state, &project, &session, guard)
                    .await;
            }
            let now_ms = chrono::Utc::now().timestamp_millis();
            // Claude refused the name: its other form once, then a final failure (never the same
            // name again).
            let result = match result {
                Err(error) if error.code == crate::session_chat_codex_picker::MODEL_NOT_FOUND_CODE => {
                    match next_model_form(&pending.id, &pending.model) {
                        Some(next) => {
                            let failing_since = if pending.failing_since > 0 {
                                pending.failing_since
                            } else {
                                attempt_started_ms
                            };
                            if let Ok(db) = open_gxserver_database(&state.paths) {
                                if let Ok(tx) = rusqlite::Transaction::new_unchecked(
                                    &db,
                                    rusqlite::TransactionBehavior::Immediate,
                                ) {
                                    let bumped = if tx
                                        .execute(
                                            "UPDATE session_chat_model_selections SET model = ?4, state = 'queued', errorMessage = ?5, retryAt = 0, failingSince = ?6 WHERE projectId = ?1 AND sessionId = ?2 AND selectionId = ?3",
                                            params![project, session, pending.id, next, error.message, failing_since],
                                        )
                                        .is_ok_and(|count| count > 0)
                                    {
                                        crate::session_chat_queue::bump_queue_version(
                                            &tx, &project, &session,
                                        )
                                        .is_ok()
                                    } else {
                                        true
                                    };
                                    if bumped {
                                        let _ = tx.commit();
                                    }
                                }
                            }
                            SELECTION_REQUESTED.notify_one();
                            crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
                                &state, &project, &session,
                            );
                            return;
                        }
                        None => Err(crate::session_chat_codex_picker::unsupported_selection(
                            format!(
                                "{} The session stays on the model it was on. Pick another model, or switch account.",
                                error.message
                            ),
                        )),
                    }
                }
                other => other,
            };
            let is_turn_running = result.as_ref().is_err_and(|error| {
                error.code == crate::session_chat_codex_picker::TURN_RUNNING_CODE
            });
            let failing_since = if result.is_ok() || is_turn_running {
                0
            } else if pending.failing_since > 0 {
                pending.failing_since
            } else {
                attempt_started_ms
            };
            let busy_wait = result.as_ref().err().and_then(|error| {
                if !is_busy(error) {
                    return busy_retry(&pending.id, error, now_ms, Waiting::default());
                }
                let db = open_gxserver_database(&state.paths).ok()?;
                // A pick replaced or discarded while this try ran keeps no busy run.
                if !read_pending(&db, &project, &session)
                    .is_some_and(|current| current.id == pending.id)
                {
                    forget_busy_run(&pending.id);
                    return None;
                }
                let waiting = waiting_behind(
                    &crate::session_chat_queue::read_session_chat_queue_snapshot_with(
                        &db, &project, &session,
                    ),
                );
                busy_retry(&pending.id, error, now_ms, waiting)
            });
            let result = result.map_err(|mut error| {
                if unconfirmed_attempts_exhausted(&state, &project, &session, &pending, &error) {
                    crate::session_chat_codex_picker::unsupported_selection(format!(
                        "The agent never confirmed this change after {MAX_UNCONFIRMED_ATTEMPTS} tries, so Ghostex stopped retrying it. {}",
                        error.message
                    ))
                } else if !is_turn_running && failure_deadline_reached(failing_since, now_ms) {
                    error.message =
                        crate::session_chat_model_selection_errors::plain_reason(&error.message);
                    error
                } else {
                    error
                }
            });
            let deadline_final = !is_turn_running
                && result.is_err()
                && failure_deadline_reached(failing_since, now_ms);
            let final_failure =
                deadline_final || result.as_ref().is_err_and(is_immediate_final_error);
            if result.is_ok() || final_failure {
                if let Ok(mut tried) = tried_model_forms().lock() {
                    tried.remove(&pending.id);
                }
                if let Ok(mut attempts) = unconfirmed_attempts().lock() {
                    attempts.remove(&pending.id);
                }
                forget_busy_run(&pending.id);
            }
            let refused_mode = result.as_ref().err().is_some_and(mode_was_refused);
            // A forbidden pick (e.g. non-owner approval raise) or an options-only final failure
            // (no model or effort change requested) must never stay in `state = 'failed'` blocking
            // later messages in the queue.
            let drop_failed_without_hold = refused_mode
                || result
                    .as_ref()
                    .err()
                    .is_some_and(|error| error.code == "forbidden")
                || (final_failure && pending.model.is_empty() && pending.effort.is_empty());
            if let Ok(db) = open_gxserver_database(&state.paths) {
                if let Ok(tx) = rusqlite::Transaction::new_unchecked(
                    &db,
                    rusqlite::TransactionBehavior::Immediate,
                ) {
                    let updated = match &result {
                        Err(_) if drop_failed_without_hold => tx.execute(
                            "DELETE FROM session_chat_model_selections WHERE projectId = ?1 AND sessionId = ?2 AND selectionId = ?3",
                            params![project, session, pending.id],
                        ),
                        Ok(_) => tx.execute(
                            "DELETE FROM session_chat_model_selections WHERE projectId = ?1 AND sessionId = ?2 AND selectionId = ?3",
                            params![project, session, pending.id],
                        ),
                        // CDXC:SessionChat 2026-09-18 WHY:
                        // A selection the terminal can never accept stops here instead of retrying:
                        // one model the CLI does not list for an account retyped `/model` into the
                        // user's pane 181 times. The row stays to carry its reason to the chat, and
                        // `failed` keeps it out of delivery, wake-keeping and the desired model.
                        // CDXC:SessionChat 2026-12-27 WHY:
                        // Issue #2774: any change still failing at the 30-second limit also moves
                        // to `state = 'failed'` here so the "Model change failed" row and red dot
                        // appear and waiting messages go out on the running model.
                        Err(error) if final_failure => tx.execute(
                            "UPDATE session_chat_model_selections SET state = 'failed', errorMessage = ?4, retryAt = 0, failingSince = ?5 WHERE projectId = ?1 AND sessionId = ?2 AND selectionId = ?3",
                            params![project, session, pending.id, error.message, failing_since],
                        ),
                        Err(error) => {
                            let delay = busy_wait.unwrap_or(RETRY_MS);
                            let retry_at = if failing_since > 0 {
                                (now_ms + delay).min(
                                    failing_since
                                        + crate::session_chat_model_selection_alert::STUCK_AFTER_MS,
                                )
                            } else {
                                now_ms + delay
                            };
                            tx.execute(
                                "UPDATE session_chat_model_selections SET state = 'queued', errorMessage = ?4, retryAt = ?5, failingSince = ?6 WHERE projectId = ?1 AND sessionId = ?2 AND selectionId = ?3",
                                params![project, session, pending.id, error.message, retry_at, failing_since],
                            )
                        }
                    };
                    let bumped = if updated.is_ok_and(|count| count > 0) {
                        crate::session_chat_queue::bump_queue_version(&tx, &project, &session)
                            .is_ok()
                    } else {
                        true
                    };
                    if bumped {
                        let _ = tx.commit();
                    }
                }
            }
            match &result {
                Ok(_) => crate::session_chat_model_selection_alert::clear_model_selection_failure(
                    &state, &project, &session,
                ),
                // The refusal is remembered, so the mode menu greys it and says why; nothing is left
                // to raise or hold (the 2026-10-31 DECISION on `note_model_selection_failure`).
                Err(error) if drop_failed_without_hold => {
                    if refused_mode {
                        crate::session_chat_mode_availability::remember_refusal(
                            &state,
                            &project,
                            &session,
                            &error.message,
                        );
                    }
                    crate::session_chat_send_diagnostics::record_send_recovery(
                        &state,
                        "sessionChatModeRefused",
                        &project,
                        &session,
                        &error.message,
                        &[],
                    );
                    crate::session_chat_model_selection_alert::clear_model_selection_failure(
                        &state, &project, &session,
                    );
                    crate::session_chat_queue_runtime::kick_session_chat_queue();
                }
                Err(error) => {
                    crate::session_chat_model_selection_alert::note_model_selection_failure(
                        &state,
                        &project,
                        &session,
                        &pending,
                        error,
                        final_failure,
                        failing_since,
                    )
                    .await
                }
            }
            crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
                &state, &project, &session,
            );
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn final_failure(message: String) -> DomainStateError {
        crate::session_chat_codex_picker::unsupported_selection(message)
    }

    #[test]
    fn a_refused_mode_is_told_apart_from_every_other_failed_change() {
        let refused = crate::session_chat_mode_availability::refusal_message(
            "bypass",
            &["auto".to_string(), "manual".to_string()],
        );
        assert!(mode_was_refused(&final_failure(refused.clone())));
        // A model the agent does not list keeps its dot and its hold.
        assert!(!mode_was_refused(&final_failure(
            "Claude's model list does not offer opus in this session, so it cannot be applied."
                .to_string()
        )));
        // Given up on after retries: the agent never said the mode was left out.
        assert!(!mode_was_refused(&final_failure(format!(
            "The agent never confirmed this change after 3 tries, so Ghostex stopped retrying it. {refused}"
        ))));
        // The same words on a retryable error are not a final answer.
        assert!(!mode_was_refused(&DomainStateError {
            code: "agentBusy",
            message: refused,
        }));
    }

    /// The bundled catalog's first-party lineups, without the live catalog.
    fn listed(agent: &str, model: &str) -> bool {
        match agent {
            "claude" => ["fable", "opus[1m]", "sonnet", "haiku"].contains(&model),
            "codex" => ["gpt-6.1-sol", "gpt-6-luna", "gpt-6-sol"].contains(&model),
            _ => false,
        }
    }

    #[test]
    fn a_codex_model_is_refused_for_claude_code() {
        let refusal = foreign_model_owner("claude", "gpt-6.1-sol", listed).unwrap();
        assert!(
            refusal.starts_with("gpt-6.1-sol is a Codex model, so it was not sent to Claude Code.")
        );
    }

    #[test]
    fn a_claude_model_is_refused_for_codex() {
        let refusal = foreign_model_owner("codex", "opus[1m]", listed).unwrap();
        assert!(
            refusal.starts_with("opus[1m] is a Claude Code model, so it was not sent to Codex.")
        );
    }

    #[test]
    fn an_agents_own_or_unlisted_model_goes_through() {
        assert_eq!(foreign_model_owner("claude", "sonnet", listed), None);
        assert_eq!(foreign_model_owner("codex", "gpt-6-luna", listed), None);
        // A full id the catalog does not list is the terminal's to judge.
        assert_eq!(
            foreign_model_owner("claude", "claude-haiku-4-5-20251001", listed),
            None
        );
        assert_eq!(foreign_model_owner("claude", "", listed), None);
    }

    #[test]
    fn agents_that_run_several_vendors_models_are_never_refused() {
        assert_eq!(foreign_model_owner("cursor", "gpt-6.1-sol", listed), None);
        assert_eq!(foreign_model_owner("antigravity", "sonnet", listed), None);
    }

    #[test]
    fn the_bundled_catalog_owns_the_reported_model() {
        assert!(foreign_model_refusal("claude", "gpt-6.1-sol").is_some());
        assert_eq!(foreign_model_refusal("codex", "gpt-6.1-sol"), None);
    }

    #[test]
    fn failure_deadline_expires_at_thirty_seconds() {
        let limit = crate::session_chat_model_selection_alert::STUCK_AFTER_MS;
        assert!(!failure_deadline_reached(0, 100_000));
        assert!(!failure_deadline_reached(1_000, 1_000 + limit - 1));
        assert!(failure_deadline_reached(1_000, 1_000 + limit));
    }
}
