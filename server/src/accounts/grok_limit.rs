//! What a Grok chat does at its plan's limit when another Grok account has room.
//!
//! CDXC:AgentProviders 2026-12-30 DECISION:
//! At its limit a Grok chat waits for the reset ([`OFFERED`]). Anything more is the user's
//! decision; a person can move a chat to another account by hand at any time.
//! SEE-ALSO: quota_wait.rs (the wait, its card and its countdown), recovery.rs (Claude and Codex).

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

use chrono::{DateTime, Utc};
use serde_json::{json, Map, Value};

use super::{continuation::SwitchSource, endpoint, launch, model::*, recovery, store};
use crate::{
    domain::{DomainRepository, DomainStateError},
    server::AppState,
    storage::open_gxserver_database,
};

/// The ways a person can pick, and a chat can take.
pub(crate) const OFFERED: &[GrokAtLimit] = &[GrokAtLimit::Wait];

/// The limit card's button that moves the chat (`restartAgent` lane, like Wait for reset).
pub(crate) const ACTION_MOVE: &str = "moveGrokAccount";

/// The accounts a chat ran out on, and when: a reading from before that says nothing about the
/// room left now, so a full account is not offered.
static RAN_OUT: LazyLock<Mutex<HashMap<String, DateTime<Utc>>>> = LazyLock::new(Default::default);

pub(crate) fn choice(registry: &Registry) -> GrokAtLimit {
    allowed(registry.grok_at_limit, OFFERED)
}

fn allowed(picked: GrokAtLimit, offered: &[GrokAtLimit]) -> GrokAtLimit {
    if offered.contains(&picked) {
        picked
    } else {
        GrokAtLimit::Wait
    }
}

/// The accounts answer's part: what is picked and, so Settings shows the row only when there is
/// something to pick, what can be.
pub(super) fn describe(registry: &Registry, value: &mut Value) {
    value["grokAtLimit"] = json!(choice(registry));
    value["grokAtLimitChoices"] = json!(OFFERED);
}

/// Settings' `setGrokAtLimit`.
pub(super) fn set(
    registry: &mut Registry,
    params: &Map<String, Value>,
) -> Result<(), DomainStateError> {
    let picked: GrokAtLimit =
        serde_json::from_value(params.get("choice").cloned().unwrap_or(Value::Null))
            .map_err(|_| DomainStateError::bad_request("Choose what a Grok chat does."))?;
    if !OFFERED.contains(&picked) {
        return Err(DomainStateError::bad_request(
            "This isn't available for Grok.",
        ));
    }
    registry.grok_at_limit = picked;
    Ok(())
}

/// The Grok account with the most room for a chat that ran out of `current` at `limited_at`.
fn with_room<'a>(
    registry: &'a Registry,
    snapshot: &Snapshot,
    current: Option<&str>,
    model: &str,
    pool: Option<&[String]>,
    ran_out: &HashMap<String, DateTime<Utc>>,
) -> Option<&'a SavedAccount> {
    recovery::ranked_in_pool(
        registry,
        snapshot,
        Provider::Grok,
        current,
        model,
        Priority::LeastUsed,
        pool,
    )
    .into_iter()
    .find(|account| {
        ran_out.get(&account.id).is_none_or(|at| {
            snapshot
                .accounts
                .iter()
                .find(|found| endpoint::account_id(found) == account.id)
                .and_then(recovery::reading_time)
                .is_some_and(|read| read > *at)
        })
    })
}

/// A chat just reached its limit: adds the account the user could move it to to its `record`.
/// Does nothing for a chat that is not Grok's, on its own login, or while only waiting is on.
pub(super) fn reached(
    state: &AppState,
    db: &rusqlite::Connection,
    project: &Value,
    session: &Value,
    model: Option<&str>,
    record: &mut Value,
) {
    if OFFERED == [GrokAtLimit::Wait]
        || launch::account_provider(project, session) != Some(Provider::Grok)
        || launch::session_uses_own_login(Provider::Grok, session)
    {
        return;
    }
    let Ok(registry) = store::read(db) else {
        return;
    };
    let choice = choice(&registry);
    if choice == GrokAtLimit::Wait {
        return;
    }
    let current = super::session_identity::display_account_id(
        &registry,
        Provider::Grok,
        session,
        &state.paths.home_dir,
    );
    let ran_out = {
        let mut ran_out = RAN_OUT.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(current) = &current {
            ran_out.insert(current.to_string(), Utc::now());
        }
        ran_out.clone()
    };
    let snapshot = state.accounts.snapshot();
    let pool = super::workspace_pool::session_pool(db, project, session, Provider::Grok);
    let Some(target) = with_room(
        &registry,
        &snapshot,
        current.as_deref(),
        &model.unwrap_or("grok").to_lowercase(),
        pool.as_deref(),
        &ran_out,
    ) else {
        return;
    };
    record["moveTo"] = json!({ "id": target.id, "name": target.name });
}

/// Moves a chat at its limit to `account` and has it go on there.
fn move_to(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    account: &str,
) -> Result<(), DomainStateError> {
    let _gate = state.accounts.mutation_gate();
    let db = open_gxserver_database(&state.paths).map_err(store::error)?;
    let repo = DomainRepository::new(&db, &state.metadata.server_id);
    let session = repo
        .get_session(project_id, session_id)?
        .ok_or_else(|| DomainStateError::not_found("This session no longer exists."))?;
    let project = repo
        .get_project(project_id)?
        .ok_or_else(|| DomainStateError::not_found("Project not found."))?;
    // Answered, dismissed or written to meanwhile.
    if !super::quota_wait::is_quota_paused(&session) {
        return Ok(());
    }
    let registry = store::read(&db)?;
    endpoint::select(
        state,
        &repo,
        &registry,
        &state.accounts.snapshot(),
        &project,
        &session,
        Some(account),
        SwitchSource::Automatic,
    )?;
    endpoint::publish(state, &repo, &session)
}

/// The limit card's button.
pub(crate) async fn answer(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<(), DomainStateError> {
    let field = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| DomainStateError::bad_request(format!("{key} is required.")))
    };
    let (project, session) = (field("projectId")?, field("sessionId")?);
    let state = state.clone();
    tokio::task::spawn_blocking(move || {
        // The account the card named, as stored: never one a client sends.
        let target = super::quota_wait::move_target(&project, &session)
            .ok_or_else(|| DomainStateError::bad_request("This limit is already over."))?;
        move_to(&state, &project, &session, &target)
    })
    .await
    .map_err(|_| DomainStateError::bad_request("Could not move this chat."))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_offered_way_is_taken() {
        use GrokAtLimit::*;
        assert_eq!(allowed(Ask, &[Wait]), Wait);
        assert_eq!(allowed(Ask, &[Wait, Ask]), Ask);
        let mut registry = Registry::default();
        let params = json!({ "choice": "ask" });
        let set = set(&mut registry, params.as_object().unwrap());
        assert_eq!(set.is_ok(), OFFERED.contains(&Ask));
    }

    #[test]
    fn a_full_account_is_not_chosen_again_until_it_is_read_again() {
        let saved = |id: &str| -> SavedAccount {
            serde_json::from_value(json!({
                "id": id, "provider": "grok", "selector": "2", "identity": id,
                "name": id, "color": "#000000", "eligible": true, "sharedHistory": true,
            }))
            .unwrap()
        };
        let read = Utc::now() - chrono::Duration::minutes(1);
        let mut snapshot = Snapshot::default();
        let mut registry = Registry::default();
        for (identity, used) in [("a", 97.0), ("b", 40.0)] {
            let mut found = crate::accounts::grok_homes::signed_out("2".into());
            found.status = "ready".into();
            found.identity = identity.into();
            found.usage = vec![UsageWindow {
                id: "sevenDay".into(),
                label: "7d".into(),
                used_percent: used,
                limit_window_seconds: None,
                resets_at: None,
                model: None,
            }];
            found.usage_updated_at = Some(read.to_rfc3339());
            registry.accounts.push(saved(&endpoint::account_id(&found)));
            snapshot.accounts.push(found);
        }
        let ids: Vec<_> = registry.accounts.iter().map(|a| a.id.clone()).collect();
        let pick = |ran_out: &HashMap<_, _>| {
            with_room(&registry, &snapshot, None, "grok", None, ran_out).map(|a| a.id.clone())
        };
        assert_eq!(pick(&HashMap::new()), Some(ids[1].clone()));
        let full = |id: &String| (id.clone(), Utc::now());
        assert_eq!(pick(&HashMap::from([full(&ids[1])])), Some(ids[0].clone()));
        assert_eq!(pick(&HashMap::from([full(&ids[0]), full(&ids[1])])), None);
        let before = HashMap::from([(ids[1].clone(), read - chrono::Duration::minutes(5))]);
        assert_eq!(pick(&before), Some(ids[1].clone()));
    }
}
