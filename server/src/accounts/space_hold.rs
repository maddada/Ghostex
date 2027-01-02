//! The account a chat of a Space starts on, settled before its agent starts (a first start, a
//! wake, a restore). A chat that isn't on one of its Space's accounts, and that no person put
//! where it is, moves to one of them first. With none of them usable on this computer it doesn't
//! start: it waits like a chat whose accounts are all at their limit, its card asks which other
//! account to use, and it starts by itself once one of the Space's accounts can be used.
//! SEE-ALSO: space_pool.rs, limit_wait.rs (the card's facts and its one bell row per Space),
//! recovery.rs (`plan_session` runs [`pass`]).

use chrono::Utc;
use serde_json::{json, Map, Value};

use super::space_pool::{self, Pick};
use super::workspace_pool::{in_pool, Pool};
use super::{drafts, endpoint, launch, limit_wait, model::*, store, wake_account};
use crate::domain::{DomainRepository, DomainStateError};
use crate::server::AppState;
use crate::session_chat_notice::{
    SessionChatTerminalNotice, SessionChatTerminalNoticeSeverity, SessionChatTerminalNoticeSource,
    SESSION_CHAT_NOTICE_USAGE_LIMIT,
};

/// Marks a wait (`accountRecovery.accountWait`) as one that keeps the agent from starting.
const HELD: &str = "held";

/// Whether `session` waits here instead of having started.
pub(super) fn is_held(session: &Value) -> bool {
    session["runtimeSettings"]["accountRecovery"]["accountWait"][HELD] == true
}

/// The limit card of a chat that waits here: its agent never ran, so no screen shows a limit.
pub(crate) fn card(project_id: &str, session_id: &str) -> Option<SessionChatTerminalNotice> {
    let wait = limit_wait::notice_wait(project_id, session_id)?;
    (wait[HELD] == true).then(|| {
        SessionChatTerminalNotice::new(
            SESSION_CHAT_NOTICE_USAGE_LIMIT,
            SessionChatTerminalNoticeSeverity::Warning,
            SessionChatTerminalNoticeSource::Watchdog,
            "No account to use here",
        )
    })
}

/// The Space's bell row while a chat of it waits here: title, subtitle and text.
pub(super) fn bell(wait: &Value, provider: Provider) -> Option<(String, String, String)> {
    let space = wait["space"]["name"].as_str()?;
    (wait[HELD] == true).then(|| {
        let provider = limit_wait::provider_title_name(provider);
        (
            format!("{space}: no {provider} account to use"),
            "Waiting to start".to_string(),
            "None of this Space's accounts can be used on this computer. Open the chat to use another one.".to_string(),
        )
    })
}

/// The row to start: `session` itself, or moved to one of its Space's accounts. Refused, with the
/// card up, when none of them can be used.
pub(super) fn before_start(
    repository: &DomainRepository<'_>,
    project: &Value,
    session: Value,
) -> Result<Value, DomainStateError> {
    let held = is_held(&session);
    let Some(provider) = launch::provider(project, &session) else {
        return Ok(session);
    };
    let pool = space_pool::of_session(repository.db, &session, provider);
    if (pool.is_none() && !held) || launch::session_uses_own_login(provider, &session) {
        return Ok(session);
    }
    let registry = store::read(repository.db)?;
    let Some(pool) = pool.filter(|pool| must_leave(&registry, &session, pool)) else {
        return match held {
            true => let_go(repository, project, session),
            false => Ok(session),
        };
    };
    match usable(&registry, &session, provider, &pool) {
        Some((account, command)) => move_to(repository, project, session, &account, command),
        None => {
            hold(repository, &registry, &session, provider, &pool)?;
            Ok(session)
        }
    }
}

/// Whether [`before_start`] would do anything to this chat.
pub(super) fn must_move(
    repository: &DomainRepository<'_>,
    project: &Value,
    session: &Value,
) -> bool {
    if is_held(session) {
        return true;
    }
    let Some(provider) = launch::provider(project, session) else {
        return false;
    };
    let Some(pool) = space_pool::of_session(repository.db, session, provider) else {
        return false;
    };
    !launch::session_uses_own_login(provider, session)
        && store::read(repository.db).map_or(true, |registry| must_leave(&registry, session, &pool))
}

/// Whether `session` has to start on one of its Space's accounts: it is on none of them and no
/// person put it where it is. An account set to Manual (rigid) keeps its chats.
fn must_leave(registry: &Registry, session: &Value, pool: &Pool) -> bool {
    let current = session["runtimeSettings"]["accountId"].as_str();
    let rigid = |id: &str| {
        let account = registry.accounts.iter().find(|a| a.id == id);
        account.is_some_and(SavedAccount::keeps_its_sessions)
    };
    space_pool::pick_of(session) == Pick::None
        && current.is_none_or(|id| !in_pool(id, Some(pool)) && !rigid(id))
}

/// The best of the Space's accounts that can start an agent here, a full one after the others.
fn usable(
    registry: &Registry,
    session: &Value,
    provider: Provider,
    pool: &Pool,
) -> Option<(SavedAccount, String)> {
    let snapshot = super::runtime::current_snapshot();
    let base = session["runtimeSettings"]["accountBaseCommand"].as_str();
    let model = super::default_account::launch_model(provider, base);
    let home = launch::home().ok()?;
    let mut ids = pool.to_vec();
    loop {
        let account = super::default_account::quick_launch_account_from_pool(
            registry, &snapshot, provider, &model, &ids,
        )?;
        match launch::launch_command(&home, account) {
            Ok(command) => return Some((account.clone(), command)),
            Err(_) => ids.retain(|id| *id != account.id),
        }
    }
}

fn move_to(
    repository: &DomainRepository<'_>,
    project: &Value,
    session: Value,
    account: &SavedAccount,
    command: String,
) -> Result<Value, DomainStateError> {
    let registry = store::read(repository.db)?;
    super::apart::refuse_move(repository.db, &registry, &session, Some(&account.id)).map_err(
        |error| DomainStateError {
            code: launch::ACCOUNT_UNAVAILABLE,
            message: error.message,
        },
    )?;
    forget(&session);
    if !drafts::needs_fresh_launch(&session) {
        if account.provider == Provider::Claude {
            let home = launch::home()?;
            let own = super::apart::own_files(&registry)?;
            super::conversation_link::bring_claude_conversation(&home, &own, &session, account)
                .map_err(|error| DomainStateError {
                    code: launch::ACCOUNT_UNAVAILABLE,
                    message: error.message,
                })?;
        }
        return wake_account::move_conversation(repository, session, account, command);
    }
    let mut runtime = without_hold(&session);
    launch::assign(&mut runtime, account, command)?;
    runtime.insert(space_pool::PICK_KEY.into(), json!({}));
    rebuilt(repository, project, &session, runtime)
}

/// A chat that no longer has to wait: a person picked an account for it, or its Space's accounts
/// don't count any more (a Space without accounts, Flow off).
fn let_go(
    repository: &DomainRepository<'_>,
    project: &Value,
    session: Value,
) -> Result<Value, DomainStateError> {
    forget(&session);
    let runtime = without_hold(&session);
    if runtime.get("accountId").is_none_or(Value::is_null) && drafts::needs_fresh_launch(&session) {
        return rebuilt(repository, project, &session, runtime);
    }
    endpoint::update_session_changes(repository, &session, &runtime, Map::new())
}

fn without_hold(session: &Value) -> Map<String, Value> {
    let runtime = session["runtimeSettings"].as_object();
    let mut runtime = runtime.cloned().unwrap_or_default();
    if is_held(session) {
        runtime.remove("accountRecovery");
    }
    runtime
}

/// `session` with its launch made again from `runtime`, as a new chat's is.
fn rebuilt(
    repository: &DomainRepository<'_>,
    project: &Value,
    session: &Value,
    mut runtime: Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let settings = session["launchSettings"].as_object();
    let mut settings = settings.cloned().unwrap_or_default();
    for key in ["agentLaunchPlan", "agentResumePlan", "agentCommand"] {
        settings.remove(key);
    }
    drafts::rebuild_launch(repository, project, session, &mut runtime, &mut settings)?;
    let mut launch = Map::new();
    launch.insert("launchSettings".into(), Value::Object(settings));
    endpoint::update_session_changes(repository, session, &runtime, launch)
}

/// Puts the card up and refuses the start.
fn hold(
    repository: &DomainRepository<'_>,
    registry: &Registry,
    session: &Value,
    provider: Provider,
    pool: &Pool,
) -> Result<(), DomainStateError> {
    let recovery = held_recovery(registry, session, provider, pool);
    let mut runtime = without_hold(session);
    runtime.insert("accountRecovery".into(), recovery);
    let saved =
        endpoint::update_session_members(repository, session, &runtime, &["accountRecovery"])?;
    limit_wait::restore(&saved);
    pool.refuse_unusable()
}

/// The wait of a chat that can't start, keeping what the user already answered on its card.
fn held_recovery(registry: &Registry, session: &Value, provider: Provider, pool: &Pool) -> Value {
    let snapshot = super::runtime::current_snapshot();
    let now = Utc::now();
    let base = session["runtimeSettings"]["accountBaseCommand"].as_str();
    let model = super::default_account::launch_model(provider, base);
    let mut wait = limit_wait::describe_in_pool(
        registry,
        &snapshot,
        provider,
        None,
        &model,
        None,
        None,
        Some(pool),
        now,
    );
    space_pool::add_card_facts(&mut wait, registry, &snapshot, provider, None, &model, pool);
    wait[HELD] = json!(true);
    wait["provider"] = json!(provider.id());
    wait["poolKey"] = json!(super::workspace_pool::pool_key(provider, Some(pool)));
    let before = &session["runtimeSettings"]["accountRecovery"];
    let was_held = is_held(session);
    let mut updated_at = json!(now.to_rfc3339());
    wait["since"] = updated_at.clone();
    if was_held {
        for key in ["since", "acknowledgedAt", "notificationId"] {
            if !before["accountWait"][key].is_null() {
                wait[key] = before["accountWait"][key].clone();
            }
        }
        updated_at = before["updatedAt"].clone();
    }
    json!({
        "status": "waiting",
        "reason": limit_wait::NO_ROOM,
        "trigger": SESSION_CHAT_NOTICE_USAGE_LIMIT,
        "attempt": 0,
        "updatedAt": updated_at,
        "accountWait": wait,
    })
}

/// Moves a chat that runs but was never used to one of its Space's accounts, for its first message:
/// it may have been made in another lane. True when it moved.
pub(super) fn move_unused(
    state: &AppState,
    pid: &str,
    sid: &str,
) -> Result<bool, DomainStateError> {
    let db = crate::storage::open_gxserver_database(&state.paths).map_err(store::error)?;
    let repository = DomainRepository::new(&db, &state.metadata.server_id);
    let (Some(session), Some(project)) = (
        repository.get_session(pid, sid)?,
        repository.get_project(pid)?,
    ) else {
        return Ok(false);
    };
    let Some(provider) = launch::provider(&project, &session) else {
        return Ok(false);
    };
    let Some(pool) = space_pool::of_session(&db, &session, provider) else {
        return Ok(false);
    };
    let registry = store::read(&db)?;
    if session["lifecycleState"] != "running"
        || launch::session_uses_own_login(provider, &session)
        || super::disabled::switch_in_progress(&session)
        || !must_leave(&registry, &session, &pool)
        || !crate::agents::session_has_no_conversation(&db, &session)
    {
        return Ok(false);
    }
    let snapshot = state.accounts.refresh(&state.paths.home_dir, false);
    let _gate = state.accounts.mutation_gate();
    let Some((account, _)) = usable(&registry, &session, provider, &pool) else {
        hold(&repository, &registry, &session, provider, &pool)?;
        return Ok(false);
    };
    endpoint::select(
        state,
        &repository,
        &registry,
        &snapshot,
        &project,
        &session,
        Some(&account.id),
        super::continuation::SwitchSource::WithMessage,
    )?;
    Ok(true)
}

/// The recovery pass on a chat that waits here: starts it once one of its Space's accounts can be
/// used (or they don't count any more), else keeps its card and the Space's bell row true.
pub(super) fn pass(
    state: &AppState,
    repository: &DomainRepository<'_>,
    old: &Value,
) -> Result<(), DomainStateError> {
    let text = |key: &str| old[key].as_str().unwrap_or_default();
    let _gate = state.accounts.mutation_gate();
    let Some(session) = repository.get_session(text("projectId"), text("sessionId"))? else {
        return Ok(());
    };
    let Some(project) = repository.get_project(text("projectId"))? else {
        return Ok(());
    };
    let Some(provider) = launch::provider(&project, &session).filter(|_| is_held(&session)) else {
        return Ok(());
    };
    let registry = store::read(repository.db)?;
    let pool = space_pool::of_session(repository.db, &session, provider)
        .filter(|pool| must_leave(&registry, &session, pool));
    let Some(pool) = pool.filter(|pool| usable(&registry, &session, provider, pool).is_none())
    else {
        return endpoint::cycle(state, repository, &session, "/api/wakeSession");
    };
    let mut recovery = held_recovery(&registry, &session, provider, &pool);
    let wait = recovery["accountWait"].clone();
    limit_wait::enter_in_pool(
        state,
        repository,
        &session,
        &mut recovery,
        wait,
        provider,
        Some(&pool),
    );
    if session["runtimeSettings"]["accountRecovery"] == recovery {
        return Ok(());
    }
    super::recovery::save(state, repository, &session, recovery)
}

/// A person picked the account of a chat that waited here: it starts on it now.
pub(super) fn picked(
    state: &AppState,
    repository: &DomainRepository<'_>,
    session: &Value,
    account_id: &str,
    source: super::continuation::SwitchSource,
) -> Result<(), DomainStateError> {
    forget(session);
    let runtime = &session["runtimeSettings"];
    // A switch to another account ended the wait and noted the pick (`endpoint::select`).
    if runtime["accountId"].as_str() == Some(account_id) {
        let mut runtime = without_hold(session);
        space_pool::note_switch(&state.paths, &mut runtime, source);
        endpoint::update_session_changes(repository, session, &runtime, Map::new())?;
    } else if session["lifecycleState"] == "running" {
        return Ok(());
    }
    endpoint::cycle(state, repository, session, "/api/wakeSession")
}

/// Takes the card down.
fn forget(session: &Value) {
    if is_held(session) {
        limit_wait::drop_wait(session);
    }
}
