//! Autopilot's account switch: a session that sits at a usage limit its own policy does not switch
//! away from (Continue automatically off, or "Wait" at a limit) moves to the ready account with
//! the most room, the way the recovery pass picks one, and gets "." so it carries on.
//!
//! SEE-ALSO: server/src/server/autopilot_runtime.rs (when it is called), server/src/accounts/recovery.rs (the pass that switches on its own when the policy says so).

use serde_json::{json, Map};

use super::{cli, launch, model::*, recovery, store};
use crate::{domain::DomainRepository, domain::DomainStateError, server::AppState};

/// What the switch did.
pub(crate) enum AutopilotSwitch {
    /// Moved to this account (its number and email).
    Moved(String),
    /// The policy switches on its own; Autopilot leaves it to the recovery pass.
    PolicySwitches,
    /// A session on its own login, or not a Claude or Codex session.
    NotSwitchable,
    /// No other account is signed in with room.
    NoRoom,
}

/// BLOCKING (an accounts read, then the in-place restart, up to 90 seconds).
pub(crate) fn switch_at_limit(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) -> Result<AutopilotSwitch, DomainStateError> {
    let snapshot = state.accounts.refresh(&state.paths.home_dir, false);
    let db = crate::storage::open_gxserver_database(&state.paths).map_err(store::error)?;
    let repository = DomainRepository::new(&db, &state.metadata.server_id);
    let registry = store::read(&db)?;
    let Some(session) = repository.get_session(project_id, session_id)? else {
        return Ok(AutopilotSwitch::NotSwitchable);
    };
    let Some(project) = repository.get_project(project_id)? else {
        return Ok(AutopilotSwitch::NotSwitchable);
    };
    let Some(provider) = launch::provider(&project, &session) else {
        return Ok(AutopilotSwitch::NotSwitchable);
    };
    if launch::session_uses_own_login(provider, &session) {
        return Ok(AutopilotSwitch::NotSwitchable);
    }
    let policy = launch::effective_policy(&registry, provider, &session);
    if policy.enabled && policy.at_limit == LimitAction::Switch {
        return Ok(AutopilotSwitch::PolicySwitches);
    }
    let current = super::session_identity::display_account_id(
        &registry,
        provider,
        &session,
        &state.paths.home_dir,
    )
    .map(str::to_string);
    let workspace_pool = super::workspace_pool::session_pool(&db, &project, &session, provider);
    let Some(target) = recovery::ranked_in_pool(
        &registry,
        &snapshot,
        provider,
        current.as_deref(),
        super::reset_used::session_model(&session).unwrap_or_default(),
        policy.priority,
        workspace_pool.as_deref(),
    )
    .into_iter()
    .next()
    .map(|account| account.id.clone()) else {
        return Ok(AutopilotSwitch::NoRoom);
    };
    let mut params = Map::new();
    params.insert("projectId".into(), json!(project_id));
    params.insert("sessionId".into(), json!(session_id));
    params.insert("account".into(), json!(target));
    params.insert("force".into(), json!(true));
    let result = SWITCHING.with(|switching| {
        switching.set(true);
        let result = cli::switch_session(state, &params);
        switching.set(false);
        result
    })?;
    if result["status"].as_str() == Some("failed") {
        return Err(DomainStateError::bad_request(
            result["error"]
                .as_str()
                .or(result["message"].as_str())
                .unwrap_or("The switch did not finish.")
                .to_string(),
        ));
    }
    // "account ST": by its short name or email, never its slot number (CDXC:AgentProviders
    // 2026-12-03 on `SavedAccount::display_name`).
    let name = registry
        .accounts
        .iter()
        .find(|account| account.id == target)
        .map(launch::saved_account_label)
        .or_else(|| {
            result["account"]["email"]
                .as_str()
                .filter(|email| !email.is_empty())
                .map(str::to_string)
        })
        .unwrap_or_else(|| "another account".to_string());
    Ok(AutopilotSwitch::Moved(name))
}

/// Whether a usage window applies to `model`: shared windows (`window.model.is_none()`) always
/// apply; model-specific windows (e.g. `seven_day_sonnet`) apply only when `model` is known and
/// names that model, so a full Sonnet window never poisons Opus or provider-wide checks.
pub(super) fn window_applies_to_model(window: &UsageWindow, model: Option<&str>) -> bool {
    let Some(window_model) = window
        .model
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return true;
    };
    let Some(model) = model.map(str::trim).filter(|value| !value.is_empty()) else {
        return false;
    };
    let model_lower = model.to_lowercase();
    let window_lower = window_model.to_lowercase();
    model_lower.contains(&window_lower) || window_lower.contains(&model_lower)
}

/// Like `provider_has_eligible_room_for_model` for any model, scoped to `allowed_ids` when a
/// workspace pins a Claude pool.
pub(super) fn provider_has_eligible_room_in_pool(
    registry: &Registry,
    snapshot: &Snapshot,
    provider: Provider,
    allowed_ids: Option<&[String]>,
) -> bool {
    provider_has_eligible_room_for_model_in_pool(registry, snapshot, provider, None, allowed_ids)
}

/// Whether `provider` has at least one auto-switchable account (`eligible && !user_disabled`,
/// signed in, with a ready reading and every usage window under 100%), scoped to `model` when
/// known (shared windows always count; model-specific windows count only when `model` matches
/// them).
///
/// CDXC:Autopilot 2026-11-22 WHY:
/// `agent_has_room` used to read only the raw discovered snapshot and ignore `SavedAccount::auto_switchable()`, so a manual-only account at 0% tricked Autopilot into thinking Claude still had room while every eligible account was at 100%.
pub(super) fn provider_has_eligible_room_for_model(
    registry: &Registry,
    snapshot: &Snapshot,
    provider: Provider,
    model: Option<&str>,
) -> bool {
    provider_has_eligible_room_for_model_in_pool(registry, snapshot, provider, model, None)
}

/// Like `provider_has_eligible_room_for_model`, additionally scoped to `allowed_ids` when a
/// workspace pins a Claude account pool.
pub(super) fn provider_has_eligible_room_for_model_in_pool(
    registry: &Registry,
    snapshot: &Snapshot,
    provider: Provider,
    model: Option<&str>,
    allowed_ids: Option<&[String]>,
) -> bool {
    // Before the first accounts discovery completes, assume room so startup does not park early.
    if snapshot.fetched_at.is_none() {
        return true;
    }
    let has_window_room = |account: &DiscoveredAccount| {
        account.status == "ready"
            && (account.usage_error.is_none() || account.long_token && account.usage_stale)
            && account
                .limits()
                .filter(|window| window_applies_to_model(window, model))
                .all(|window| window.used_percent < 100.0)
    };
    let scoped = allowed_ids.is_some_and(|ids| !ids.is_empty());
    let saved: Vec<_> = registry
        .accounts
        .iter()
        .filter(|account| {
            account.provider == provider && super::workspace_pool::in_pool(&account.id, allowed_ids)
        })
        .collect();
    if saved.is_empty() {
        if scoped {
            return false;
        }
        let discovered: Vec<_> = snapshot
            .accounts
            .iter()
            .filter(|account| account.provider == provider)
            .collect();
        return discovered.is_empty() || discovered.iter().any(|account| has_window_room(account));
    }
    saved
        .into_iter()
        .filter(|account| account.auto_switchable())
        .any(|saved| {
            snapshot.accounts.iter().any(|discovered| {
                super::endpoint::account_id(discovered) == saved.id && has_window_room(discovered)
            })
        })
}

/// How long an agent Ghostex reads no accounts for counts as at its limit when its notice names
/// no reset: the supervisor tries it again after this.
const UNTRACKED_LIMIT_MS: i64 = 30 * 60_000;

/// Agents Ghostex reads no accounts or usage for (Antigravity and the rest), with the model, that
/// were last seen at their usage limit, and until when (Unix ms). An empty model stands for the
/// whole agent.
fn untracked_limits() -> &'static std::sync::Mutex<std::collections::HashMap<(String, String), i64>>
{
    static LIMITS: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<(String, String), i64>>,
    > = std::sync::OnceLock::new();
    LIMITS.get_or_init(Default::default)
}

fn tracked_provider(agent: &str) -> Option<Provider> {
    match crate::agents::identity::normalize_agent_id(Some(agent)).as_deref() {
        Some("claude" | "openclaude") => Some(Provider::Claude),
        Some("codex") => Some(Provider::Codex),
        _ => None,
    }
}

fn limit_key(agent: &str, model: Option<&str>) -> (String, String) {
    (
        agent.trim().to_ascii_lowercase(),
        model
            .map(str::trim)
            .unwrap_or_default()
            .to_ascii_lowercase(),
    )
}

/// Notes that a session of `agent` on `model` sits at its usage limit, for an agent Ghostex reads
/// no accounts for (Claude's and Codex's room comes from their accounts): it has no room until
/// `reset_in` (the notice's own "resets in"), else for half an hour. Returns whether it noted it.
///
/// CDXC:Autopilot 2026-11-26 WHY:
/// Issue #765: `agent_has_room` answered yes for every agent but Claude and Codex, so an Antigravity supervisor at its limit was woken again and again and never left for a model with room. Ghostex reads no accounts for those agents, so the supervisor's own usage-limit notice is what says it is out of room, for that model, until the reset it names.
pub(crate) fn note_untracked_limit(
    agent: &str,
    model: Option<&str>,
    reset_in: Option<chrono::Duration>,
    now_ms: i64,
) -> bool {
    if tracked_provider(agent).is_some() {
        return false;
    }
    let until = now_ms
        + reset_in
            .map(|reset| reset.num_milliseconds())
            .filter(|ms| *ms > 0)
            .unwrap_or(UNTRACKED_LIMIT_MS);
    if let Ok(mut limits) = untracked_limits().lock() {
        limits.insert(limit_key(agent, model), until);
    }
    true
}

/// Whether an agent Ghostex reads no accounts for was seen at its limit on `model` (or on the
/// whole agent) and that limit has not reset yet.
fn untracked_at_limit(agent: &str, model: Option<&str>, now_ms: i64) -> bool {
    let Ok(mut limits) = untracked_limits().lock() else {
        return false;
    };
    limits.retain(|_, until| *until > now_ms);
    limits.contains_key(&limit_key(agent, model)) || limits.contains_key(&limit_key(agent, None))
}

/// Whether an agent has room to start or wake on, for `model` when known.
///
/// Claude and Codex: an eligible auto-switchable account with room: no saved account at all (it
/// runs on the plain login), or an `auto_switchable()` ready one with every usage window that
/// applies to `model` under its limit. Never counts manual-only or disabled accounts. Every other
/// agent: unless it was seen at its usage limit on that model and the limit has not reset
/// ([`note_untracked_limit`]).
pub(crate) fn agent_has_room(
    paths: &crate::paths::GxserverPaths,
    agent: &str,
    model: Option<&str>,
) -> bool {
    let Some(provider) = tracked_provider(agent) else {
        return !untracked_at_limit(agent, model, chrono::Utc::now().timestamp_millis());
    };
    let snapshot = super::runtime::current_snapshot();
    if snapshot.fetched_at.is_none() {
        return true;
    }
    let Ok(db) = crate::storage::open_gxserver_database(paths) else {
        return true;
    };
    let Ok(registry) = store::read(&db) else {
        return true;
    };
    provider_has_eligible_room_for_model(&registry, &snapshot, provider, model)
}

/// How full an account may be at most for the supervisor to come back to its agent: close to the
/// limit it would only have to leave again.
const ROOM_TO_COME_BACK_PERCENT: f64 = 90.0;

/// What Ghostex knows about an agent's room for `model`, for the supervisor that already runs on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AgentRoom {
    /// An account it may use has room ([`agent_has_room`]).
    Room,
    /// No account it may use has a current reading with room, but one of them could not be read
    /// just now (its login is being renewed, its usage page did not answer) and was not full when
    /// last read.
    Unread,
    /// No account it may use has room, but one that was not full when last read shows as signed out
    /// or is missing: a login that is just being renewed looks like that for a moment.
    SignedOut,
    /// Every account it may use was at its limit when last read.
    Full,
}

/// Whether `account`'s last reading, however old, has no window that is still full: a full one whose
/// reset has passed since counts as free again.
fn was_not_full(account: &DiscoveredAccount, model: Option<&str>, now_ms: i64) -> bool {
    account
        .limits()
        .filter(|window| window_applies_to_model(window, model))
        .all(|window| {
            window.used_percent < 100.0
                || window
                    .resets_at
                    .as_deref()
                    .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
                    .is_some_and(|at| at.timestamp_millis() <= now_ms)
        })
}

fn provider_room_for_model(
    registry: &Registry,
    snapshot: &Snapshot,
    provider: Provider,
    model: Option<&str>,
    now_ms: i64,
) -> AgentRoom {
    if provider_has_eligible_room_for_model(registry, snapshot, provider, model) {
        return AgentRoom::Room;
    }
    let accounts = eligible_accounts(registry, snapshot, provider);
    let mut not_full = accounts
        .iter()
        .filter(|account| account.status != "disabled" && was_not_full(account, model, now_ms));
    if not_full
        .clone()
        .any(|account| account.status == "ready" && account.usage_error.is_some())
    {
        AgentRoom::Unread
    } else if accounts.is_empty() || not_full.next().is_some() {
        AgentRoom::SignedOut
    } else {
        AgentRoom::Full
    }
}

/// The accounts of `provider` Autopilot may use, as last read: the saved ones it may switch to, or
/// every one found when none is saved.
fn eligible_accounts<'a>(
    registry: &Registry,
    snapshot: &'a Snapshot,
    provider: Provider,
) -> Vec<&'a DiscoveredAccount> {
    let saved: Vec<_> = registry
        .accounts
        .iter()
        .filter(|account| account.provider == provider)
        .collect();
    snapshot
        .accounts
        .iter()
        .filter(|account| account.provider == provider)
        .filter(|account| {
            saved.is_empty()
                || saved.iter().any(|saved| {
                    saved.auto_switchable() && super::endpoint::account_id(account) == saved.id
                })
        })
        .collect()
}

fn provider_has_room_to_come_back(
    registry: &Registry,
    snapshot: &Snapshot,
    provider: Provider,
    model: Option<&str>,
) -> bool {
    // Nothing read yet says nothing about room.
    if snapshot.fetched_at.is_none() {
        return false;
    }
    let accounts = eligible_accounts(registry, snapshot, provider);
    if accounts.is_empty() {
        // The agent's plain login: Ghostex reads no usage for it.
        return provider_has_eligible_room_for_model(registry, snapshot, provider, model);
    }
    accounts.iter().any(|account| {
        account.status == "ready"
            && (account.usage_error.is_none() || account.long_token && account.usage_stale)
            && !account.usage.is_empty()
            && account
                .limits()
                .filter(|window| window_applies_to_model(window, model))
                .all(|window| window.used_percent <= ROOM_TO_COME_BACK_PERCENT)
    })
}

/// What Ghostex knows about `agent`'s room on `model`.
///
/// CDXC:Autopilot 2026-12-30 WHY:
/// The supervisor left Claude for Codex while two Claude accounts had most of their week left: an account whose usage could not be read for a moment counted like one at its limit. A supervisor leaves its agent only when that agent was at its limit when last read ([`AgentRoom::Full`]), or stayed signed out for a while ([`AgentRoom::SignedOut`], server/src/server/autopilot_judge.rs `stays_on`).
pub(crate) fn agent_room(
    paths: &crate::paths::GxserverPaths,
    agent: &str,
    model: Option<&str>,
) -> AgentRoom {
    if let (Some(provider), Some((registry, snapshot))) = (tracked_provider(agent), read_now(paths))
    {
        return provider_room_for_model(
            &registry,
            &snapshot,
            provider,
            model,
            chrono::Utc::now().timestamp_millis(),
        );
    }
    if agent_has_room(paths, agent, model) {
        AgentRoom::Room
    } else {
        AgentRoom::Full
    }
}

/// Whether `agent` has enough room on `model` for the supervisor to come back to it: an account it
/// may use with a current reading and every window at most [`ROOM_TO_COME_BACK_PERCENT`] used.
pub(crate) fn agent_has_room_to_come_back(
    paths: &crate::paths::GxserverPaths,
    agent: &str,
    model: Option<&str>,
) -> bool {
    let Some(provider) = tracked_provider(agent) else {
        return agent_has_room(paths, agent, model);
    };
    read_now(paths).is_some_and(|(registry, snapshot)| {
        provider_has_room_to_come_back(&registry, &snapshot, provider, model)
    })
}

fn read_now(paths: &crate::paths::GxserverPaths) -> Option<(Registry, Snapshot)> {
    let snapshot = super::runtime::current_snapshot();
    let db = crate::storage::open_gxserver_database(paths).ok()?;
    Some((store::read(&db).ok()?, snapshot))
}

thread_local! {
    static SWITCHING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether this thread is in Autopilot's own switch, so the switch card names Autopilot
/// (`accountSwitch.source: "autopilot"`, endpoint.rs).
///
/// CDXC:Autopilot 2026-12-05 DECISION:
/// User (Q513 A, Q524 A): the usage-limit switch card names Autopilot while it switches and after ("Autopilot is switching to Work", then "Autopilot switched to Work"). Autopilot's switch was filed as one the user made, so its card also said "Send your next message" although Autopilot already sent one. An older chat core reads the new source as a switch made by hand, as before.
pub(crate) fn switching() -> bool {
    SWITCHING.with(std::cell::Cell::get)
}

#[cfg(test)]
mod room_tests {
    use super::*;

    /// One Claude account, as a reading leaves it.
    fn room(status: &str, used: &[f64], error: bool) -> AgentRoom {
        let account = DiscoveredAccount {
            provider: Provider::Claude,
            selector: "1".into(),
            identity: "a".into(),
            name: "A".into(),
            email: String::new(),
            status: status.into(),
            shared_history: true,
            usage: used
                .iter()
                .map(|used_percent| UsageWindow {
                    id: "sevenDay".into(),
                    label: "7d".into(),
                    used_percent: *used_percent,
                    limit_window_seconds: None,
                    resets_at: None,
                    model: None,
                })
                .collect(),
            reset_credits: None,
            reset_credit_details: None,
            reset_credits_error: None,
            usage_updated_at: None,
            usage_error: error.then(|| "Usage could not be read.".into()),
            usage_stale: error,
            plan: None,
            login_ends_at: None,
            long_token: false,
        };
        let snapshot = Snapshot {
            accounts: vec![account],
            errors: Default::default(),
            fetched_at: Some(std::time::Instant::now()),
        };
        provider_room_for_model(
            &Registry::default(),
            &snapshot,
            Provider::Claude,
            Some("opus[1m]"),
            0,
        )
    }

    #[test]
    fn usage_that_cannot_be_read_is_not_a_full_account() {
        assert_eq!(room("ready", &[40.0], false), AgentRoom::Room);
        assert_eq!(room("ready", &[100.0], false), AgentRoom::Full);
        // The last known reading decides; without any, nothing says it is full.
        assert_eq!(room("ready", &[40.0], true), AgentRoom::Unread);
        assert_eq!(room("ready", &[], true), AgentRoom::Unread);
        assert_eq!(room("ready", &[100.0], true), AgentRoom::Full);
        // A login being renewed.
        assert_eq!(room("loginRequired", &[40.0], true), AgentRoom::SignedOut);
        assert_eq!(room("loginRequired", &[100.0], true), AgentRoom::Full);
    }
}
