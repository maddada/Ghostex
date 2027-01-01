//! CDXC:AgentProviders 2026-10-11 WHY:
//! A sleeping session woke on its saved account even when that account's trusted reading already showed it at its limit: G9ow7 woke on slot 3 (weekly 100%) for a chat message, hit "You've hit your weekly limit" 9 seconds later, and only then did recovery move it to slot 2. Waking now moves such a session to the best account with room first, with the ranking and trusted-room rule recovery uses (`recovery::ranked`), so the resumed CLI never starts on a login that cannot answer.
//! A session on its own login keeps it (CDXC:AgentProviders 2026-10-09 in launch.rs), a session whose recovery the user stopped or whose provider rule waits at a limit keeps its account, and with no account that has room the session wakes on its saved account as before. Drafts and sessions without a conversation to resume keep their own launch rebuild path (drafts.rs).
use super::{drafts, endpoint, launch, model::*, recovery, store};
use crate::domain::{DomainRepository, DomainStateError};
use chrono::{DateTime, Utc};
use serde_json::{json, Value};

/// Returns the row the wake should launch: `session` itself, or the row rebound to an account with room.
pub(crate) fn rebind_exhausted(
    repository: &DomainRepository<'_>,
    project: &Value,
    session: Value,
) -> Result<Value, DomainStateError> {
    let session = super::apart::claimed(repository, session)?;
    let session = rebind(repository, project, session)?;
    super::apart::before_start(repository, &session)?;
    Ok(session)
}

fn rebind(
    repository: &DomainRepository<'_>,
    project: &Value,
    session: Value,
) -> Result<Value, DomainStateError> {
    let session = super::space_hold::before_start(repository, project, session)?;
    // A `/login` typed in this chat while its account runs on a one-year sign-in.
    let runtime = &session["runtimeSettings"];
    if runtime["accountProvider"] == "claude" {
        if let (Ok(home), Some(slot)) = (launch::home(), runtime["accountSlot"].as_str()) {
            // Short: this can run under the lock every send needs. Refused, the sign-in stays.
            let wait = std::time::Duration::from_secs(3);
            if super::restore::rescue(&home, slot, wait) == super::restore::Rescue::Waits {
                return Err(DomainStateError::bad_request(
                    "You signed in to this account just now, and Ghostex is still saving that. Try again in a moment.",
                ));
            }
        }
    }
    let Some((account, command)) = rebind_target(repository, project, &session)? else {
        refuse_turned_off(repository, project, &session)?;
        return Ok(session);
    };
    // A conversation the account with room cannot read stays on its saved account (conversation_link.rs).
    if account.provider == Provider::Claude
        && launch::home()
            .and_then(|home| {
                let own = super::apart::own_files(&store::read(repository.db)?)?;
                super::conversation_link::bring_claude_conversation(&home, &own, &session, &account)
            })
            .is_err()
    {
        refuse_turned_off(repository, project, &session)?;
        return Ok(session);
    }
    move_conversation(repository, session, &account, command)
}

/// The row with its conversation resuming on `account` from its next start.
pub(super) fn move_conversation(
    repository: &DomainRepository<'_>,
    session: Value,
    account: &SavedAccount,
    command: String,
) -> Result<Value, DomainStateError> {
    let runtime = &session["runtimeSettings"];
    let current = runtime["accountId"].as_str().unwrap_or_default();
    let provider = account.provider;
    let mut runtime = runtime.as_object().cloned().unwrap_or_default();
    launch::assign(&mut runtime, account, command)?;
    // Recorded as an automatic switch, so the error episode stays (api_errors::switch_recovery).
    super::api_errors::switch_recovery(&mut runtime, None, true);
    // The resumed CLI repaints the old login's limit from the transcript, which must not read as the new login's limit (see `endpoint::select`).
    let switched_at = Utc::now();
    runtime.remove("accountSuppressedUsageNotice");
    runtime.insert(
        "accountSuppressedUsageNoticeAt".into(),
        json!(switched_at.to_rfc3339()),
    );
    runtime.insert(
        "accountSwitch".into(),
        json!({
            "id": uuid::Uuid::new_v4().to_string(),
            "provider": provider,
            "source": "automatic",
            "phase": "success",
            "accountReady": true,
            "fromAccountId": current,
            "toAccountId": account.id,
            "leftAt": switched_at.to_rfc3339(),
            "updatedAt": switched_at.to_rfc3339(),
        }),
    );
    let mut launch_settings = session["launchSettings"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    for key in ["agentLaunchPlan", "agentResumePlan", "agentCommand"] {
        launch_settings.remove(key);
    }
    let launch_settings = json!({ "launchSettings": launch_settings });
    let updated = endpoint::update_session_changes(
        repository,
        &session,
        &runtime,
        launch_settings.as_object().cloned().unwrap_or_default(),
    )?;
    super::live_usage::session_account_changed(
        session["projectId"].as_str().unwrap_or_default(),
        session["sessionId"].as_str().unwrap_or_default(),
        Some(account.id.as_str()),
    );
    crate::session_chat_notice::suppress_account_usage_notice(
        session["projectId"].as_str().unwrap_or_default(),
        session["sessionId"].as_str().unwrap_or_default(),
        switched_at,
    );
    super::removed_account::sync_session_from_db(
        repository,
        session["projectId"].as_str().unwrap_or_default(),
        session["sessionId"].as_str().unwrap_or_default(),
    );
    Ok(updated)
}

/// Whether a wake would start this chat's agent just as it is now: on the account it has, which can
/// be used. Changes nothing, so an account that needs a sign-in counts as no: [`rebind_target`]
/// would restore its login to find out.
pub(crate) fn starts_as_it_is(
    repository: &DomainRepository<'_>,
    project: &Value,
    session: &Value,
) -> bool {
    let current = session["runtimeSettings"]["accountId"].as_str();
    let needs_sign_in = super::runtime::current_snapshot()
        .accounts
        .iter()
        .any(|d| Some(endpoint::account_id(d).as_str()) == current && d.status == "loginRequired");
    !needs_sign_in
        && !super::space_hold::must_move(repository, project, session)
        && matches!(rebind_target(repository, project, session), Ok(None))
        && refuse_turned_off(repository, project, session).is_ok()
        && launch::validate_session(repository, session).is_ok()
}

/// A wake that stays on an account the user turned off (no working account to move to) is refused with a message saying so, instead of typing a command cswap can only refuse.
fn refuse_turned_off(
    repository: &DomainRepository<'_>,
    project: &Value,
    session: &Value,
) -> Result<(), DomainStateError> {
    let runtime = &session["runtimeSettings"];
    let Some(current) = runtime["accountId"].as_str() else {
        return Ok(());
    };
    if launch::account_provider(project, session).is_none() || drafts::needs_fresh_launch(session) {
        return Ok(());
    }
    let registry = store::read(repository.db)?;
    let Some(account) = registry
        .accounts
        .iter()
        .find(|a| a.id == current && a.user_disabled)
    else {
        return Ok(());
    };
    if account.keep_apart {
        return Err(launch::account_refusal(
            session,
            Some(account.provider),
            &format!(
                "{}, which is turned off in Settings > Accounts and keeps its chats apart, so no other account can take it over. Turn it on there first",
                launch::saved_account_label(account),
            ),
        ));
    }
    let other = account.provider.label();
    Err(launch::account_refusal(
        session,
        Some(account.provider),
        &format!(
            "{}, which is turned off in Settings > Accounts, and no other {other} account is ready to take it over. Turn an account on, or switch this session to another account",
            launch::saved_account_label(account),
        ),
    ))
}

/// CDXC:AgentProviders 2026-10-14 WHY:
/// A wake on a cswap account with no saved login on this computer cannot start the CLI at all (the session G7v5a woke on slot 5 of a loaner Mac, printed "Account-5 has no stored credentials" twice and dropped to the shell with the user's message held). Like a disabled login (CDXC:AgentProviders 2026-10-08 in disabled.rs), waiting never brings it back, so the wake moves such a session to a working account even when the provider's rule waits at a limit. A session on its own login or one whose last account switch failed keeps its account and shows the sign-in card (session_chat_notice/start_failure.rs) instead.
/// CDXC:AgentProviders 2026-10-21 DECISION:
/// User (Q376, "Move sessions off an unusable account on resume"): a wake or restore never types a command that can only fail. Besides a signed-out login, an account the user turned off in Settings (`user_disabled`) or one whose organization disabled subscription access (`disabled`) moves the session too, whatever Continue automatically says (session G2nir restored on turned-off slot 3, cswap printed "Account-3 has no stored credentials"). The target is picked like a new session's account (default_account.rs), else the best Automatic account with room; never a Manual one unless the user pinned it for new sessions. The move is recorded as an automatic account switch, so the session shows which account it moved to. With no working account, a turned-off account refuses the wake with a message saying so (`rebind_exhausted`). Sessions still running on a turned-off account keep running (the 2026-10-14 DECISION on `SavedAccount::user_disabled`); only their next start moves.
/// CDXC:AgentProviders 2026-10-24 DECISION:
/// User (answer 1A to "move a session whose account was removed?"): a session whose account was removed from Ghostex moves the same way on its next wake or restore, so the "account was removed" refusal (`launch::validate_session`, run after this move) only shows when no account is usable.
/// The account a wake of `session` should move to and its launch command, or `None` to keep the saved account.
pub(crate) fn rebind_target(
    repository: &DomainRepository<'_>,
    project: &Value,
    session: &Value,
) -> Result<Option<(SavedAccount, String)>, DomainStateError> {
    let Some(provider) = launch::provider(project, session) else {
        return Ok(None);
    };
    let runtime = &session["runtimeSettings"];
    let Some(current) = runtime["accountId"].as_str() else {
        return Ok(None);
    };
    if launch::session_uses_own_login(provider, session)
        || runtime["accountRecoverySuppressed"].as_bool() == Some(true)
        || drafts::needs_fresh_launch(session)
    {
        return Ok(None);
    }
    let registry = store::read(repository.db)?;
    let policy = launch::effective_policy(&registry, provider, session);
    let snapshot = super::runtime::current_snapshot();
    let reading = snapshot
        .accounts
        .iter()
        .find(|d| endpoint::account_id(d) == current);
    // A Needs sign-in Claude account whose login this computer still holds is restored and kept (restore.rs).
    let restored = provider == Provider::Claude
        && reading.is_some_and(|d| {
            d.status == "loginRequired"
                && launch::home().is_ok_and(|home| super::restore::before_start(&home, &d.selector))
        });
    // One kept apart and removed from Ghostex is in no list, and its chats still stay put.
    if super::apart::kept(repository.db)?.contains(current) {
        return Ok(None);
    }
    // An account set to Manual (rigid) keeps the session even when its login stopped
    // working: the start shows its sign-in or refusal card instead of a silent move
    // (`SavedAccount::keeps_its_sessions`; at a limit `effective_policy` waits).
    if registry
        .accounts
        .iter()
        .find(|a| a.id == current)
        .is_some_and(SavedAccount::keeps_its_sessions)
    {
        return Ok(None);
    }
    let unusable = !restored && account_unusable(&registry, reading, current);
    // "Once" on an account outside its Space ends here when one of the Space's has room again.
    let borrowed = super::space_pool::borrows(repository.db, session, provider);
    if !unusable && !borrowed && (!policy.enabled || policy.at_limit != LimitAction::Switch) {
        return Ok(None);
    }
    let model = runtime["accountBaseCommand"]
        .as_str()
        .or_else(|| runtime["agentCommand"].as_str())
        .and_then(|command| command_model(command, provider.id()))
        .unwrap_or_default();
    if !unusable && !borrowed && !reading.is_some_and(|d| at_limit(d, &model, Utc::now())) {
        return Ok(None);
    }
    let workspace_pool =
        super::workspace_pool::session_pool(repository.db, project, session, provider);
    let ranked = recovery::ranked_in_pool(
        &registry,
        &snapshot,
        provider,
        Some(current),
        &model,
        policy.priority,
        workspace_pool.as_deref(),
    );
    let new_session_account = unusable
        .then(|| {
            super::default_account::quick_launch_account(&registry, &snapshot, provider, &model)
        })
        .flatten()
        .filter(|account| {
            account.id != current
                && !account.user_disabled
                && account.disabled.is_none()
                && super::workspace_pool::in_pool(&account.id, workspace_pool.as_deref())
                && snapshot
                    .accounts
                    .iter()
                    .find(|d| endpoint::account_id(d) == account.id)
                    .is_some_and(|d| d.status == "ready" && !at_limit(d, &model, Utc::now()))
        });
    let Some(account) = new_session_account.or_else(|| ranked.into_iter().next()) else {
        return Ok(None);
    };
    // Its conversation may belong to an account kept apart, whichever the chat is saved with.
    if super::apart::Moves::of(repository.db, &registry, session)?
        .refusal(Some(&account.id))
        .is_some()
    {
        return Ok(None);
    }
    // A login cswap cannot launch right now keeps the wake on the saved account, as before this rule.
    let Ok(command) = launch::home().and_then(|home| launch::launch_command(&home, account)) else {
        return Ok(None);
    };
    Ok(Some((account.clone(), command)))
}

/// Whether the session's account can never start the CLI as it is: removed from Ghostex, signed out, turned off by the user, or refused by its organization.
fn account_unusable(
    registry: &Registry,
    reading: Option<&DiscoveredAccount>,
    current: &str,
) -> bool {
    reading.is_some_and(|d| d.status == "loginRequired")
        || registry
            .accounts
            .iter()
            .find(|a| a.id == current)
            .is_none_or(|a| a.user_disabled || a.disabled.is_some())
}

/// A reading cswap trusts for switching that shows a window this model uses at 100%, with its reset still ahead.
pub(super) fn at_limit(account: &DiscoveredAccount, model: &str, now: DateTime<Utc>) -> bool {
    account.status == "ready"
        && account.usage_error.is_none()
        && account
            .limits()
            .filter(|w| recovery::relevant(w, model))
            .any(|w| {
                w.used_percent >= 100.
                    && w.resets_at
                        .as_deref()
                        .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
                        .is_none_or(|t| t > now)
            })
}

/// The model the saved command launches with (`--model`, Codex's `-m`), which decides the usage windows that apply.
pub(crate) fn command_model(command: &str, agent: &str) -> Option<String> {
    let mut offset = 0;
    let mut take_value = false;
    let mut skip_value = false;
    while let Some((start, end, word)) = crate::agents::command_word(command, offset) {
        offset = end;
        if std::mem::take(&mut take_value) {
            return Some(word);
        }
        if std::mem::take(&mut skip_value)
            || !crate::agents::is_option_word(&command[start..end], &word)
        {
            continue;
        }
        if let Some(model) = word.strip_prefix("--model=") {
            return Some(model.to_string());
        }
        if word == "--model" || (agent == "codex" && word == "-m") {
            take_value = true;
            continue;
        }
        skip_value = !word.contains('=') && crate::agents::option_takes_value(agent, &word);
    }
    None
}

/// CDXC:AgentProviders 2026-11-25 WHY: GitHub #750, "sessions that had been asleep for 6 to 12
/// days came back as running". The recovery pass wakes a sleeping session whose recovery still
/// waits on a restart (`accountRecovery.restartRequired`, recovery.rs `plan_session`), which is
/// right while that sleep is recovery's own (its sleep and wake, or a switch, failed), but the
/// flag outlived a sleep the user then asked for, so the session woke later with nobody asking
/// (reproduced on a test server). A sleep asked for through `/api/sleepSession` (the app, the
/// phone, `ghostex sleep`) ends that pending restart; the recovery itself stays, so opening the
/// session carries on from it. Recovery's own cycle and Auto Sleep do not come through here.
pub(crate) fn end_pending_restart_for_requested_sleep(
    state: &crate::server::AppState,
    params: &serde_json::Map<String, Value>,
) {
    let text = |key: &str| params.get(key).and_then(Value::as_str).map(str::trim);
    let (Some(pid), Some(sid)) = (text("projectId"), text("sessionId")) else {
        return;
    };
    let _gate = state.accounts.mutation_gate();
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return;
    };
    let repo = DomainRepository::new(&db, &state.metadata.server_id);
    let Ok(Some(session)) = repo.get_session(pid, sid) else {
        return;
    };
    let restart = "/runtimeSettings/accountRecovery/restartRequired";
    if session.pointer(restart).and_then(Value::as_bool) != Some(true) {
        return;
    }
    let mut recovery = session["runtimeSettings"]["accountRecovery"].clone();
    recovery["restartRequired"] = json!(false);
    let _ = recovery::save(state, &repo, &session, recovery);
}
