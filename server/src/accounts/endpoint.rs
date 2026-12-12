use super::{continuation::SwitchSource, helpers, launch, model::*, store};
use crate::{
    domain::{DomainRepository, DomainStateError},
    server::AppState,
};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
fn required<'a>(params: &'a Map<String, Value>, key: &str) -> Result<&'a str, DomainStateError> {
    params
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty() && s.len() < 512)
        .ok_or_else(|| DomainStateError::bad_request(format!("{key} is required.")))
}
fn provider_param(params: &Map<String, Value>) -> Result<Provider, DomainStateError> {
    serde_json::from_value(params.get("provider").cloned().unwrap_or(Value::Null))
        .map_err(|_| DomainStateError::bad_request("Choose Claude or Codex."))
}
/// A saved account no login on this computer answers to any more.
const SAVED_LOGIN_MISSING: &str = "This account isn't signed in on this computer. Reconnect it.";

pub(crate) fn account_id(account: &DiscoveredAccount) -> String {
    format!(
        "{}-{}",
        account.provider.id(),
        hex::encode(Sha256::digest(account.identity.as_bytes()))
    )
}
/// A login added to the saved accounts for the first time, with the settings a new account starts with.
///
/// CDXC:AgentProviders 2026-10-07 DECISION:
/// User: "please also make 'available for automatic switching' enabled by default for accounts when added in settings in ghostex". A newly registered account starts with `eligible: true`; Settings, `setup.rs` and the phone all add accounts through `register`, and accounts already saved keep their own value.
///
/// CDXC:AgentProviders 2026-11-03 DECISION:
/// User: "when i add an acconut in ghostex make it appear in sidebar enabled by default". A new account starts with `show_in_titlebar: true`, so its usage shows in the sidebar's account strip at once; accounts already saved keep the choice they have, including one the user hid.
pub(crate) fn new_saved_account(found: &DiscoveredAccount) -> SavedAccount {
    SavedAccount {
        id: account_id(found),
        provider: found.provider,
        selector: found.selector.clone(),
        identity: found.identity.clone(),
        name: found.name.clone(),
        color: "neutral".into(),
        indicator: String::new(),
        show_in_titlebar: true,
        eligible: true,
        shared_history: true,
        disabled: None,
        user_disabled: false,
        login_expired_at: None,
        login_confirmed_at: None,
        synced: None,
        sign_in_ignored: false,
    }
}
pub(crate) fn dispatch(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let operation = required(params, "operation")?;
    if operation.starts_with("setup") {
        return super::setup::dispatch(state, params);
    }
    if operation.starts_with("helper") {
        return super::helper_tools::dispatch(state, params);
    }
    if operation == "redeemReset" {
        return super::reset_claim::redeem(state, params);
    }
    // The Usage window (usage_summary.rs): this computer's buckets, and the user's own prices.
    if operation == "usageSummary" {
        return Ok(state.accounts.usage_summary.summary(
            &state.paths,
            crate::agent_data_access::session_scope(&state.paths),
            params,
        ));
    }
    if operation == "usageSetPrice" {
        return super::usage_prices::set_override(&state.paths, params)
            .map_err(DomainStateError::bad_request);
    }
    if operation == "readUsageNow" {
        // A usage-only account (the Antigravity entry) is read by its own reader.
        if let super::usage_only::Handled::Answer(answer) =
            super::usage_only::handle(&state.paths, params)?
        {
            return Ok(answer);
        }
        return super::usage_screen::read_now(state, params);
    }
    if operation == "usageWarningSimulate" {
        return super::usage_warning::simulate(state, params);
    }
    if operation == "resetWatch" {
        return super::reset_watch::endpoint(state, params);
    }
    if operation == "switchSession" {
        return super::cli::switch_session(state, params);
    }
    let hub_change = super::hub::handle(&state.paths, params)?;
    if let super::hub::Handled::Answer(answer) = hub_change {
        return Ok(answer);
    }
    // A hub that moved to another address (and so another id) keeps its New sessions start on pins.
    if let super::hub::Handled::Moved { from, to } = &hub_change {
        let (from, to) = (
            format!("{}{from}", super::hub::launch::ACCOUNT_PREFIX),
            format!("{}{to}", super::hub::launch::ACCOUNT_PREFIX),
        );
        let db = crate::storage::open_gxserver_database(&state.paths).map_err(store::error)?;
        let mut registry = store::read(&db)?;
        let mut changed = false;
        for choice in registry.new_session_accounts.values_mut() {
            if let NewSessionAccount::Pinned { id } = choice {
                if *id == from {
                    *id = to.clone();
                    changed = true;
                }
            }
        }
        if changed {
            store::write(&db, &registry)?;
        }
    }
    if !matches!(hub_change, super::hub::Handled::NotMine) {
        // A removed hub no longer starts new sessions: its New sessions start on pins go back to Auto.
        if operation == "hubRemove" {
            if let Some(hub_id) = params.get("hubId").and_then(Value::as_str) {
                let pinned = format!("{}{}", super::hub::launch::ACCOUNT_PREFIX, hub_id.trim());
                let db =
                    crate::storage::open_gxserver_database(&state.paths).map_err(store::error)?;
                let mut registry = store::read(&db)?;
                let before = registry.new_session_accounts.len();
                registry
                    .new_session_accounts
                    .retain(|_, c| !matches!(c, NewSessionAccount::Pinned { id } if *id == pinned));
                if registry.new_session_accounts.len() != before {
                    store::write(&db, &registry)?;
                }
            }
        }
        let mut list = Map::new();
        list.insert("operation".into(), json!("list"));
        return dispatch(state, &list);
    }
    match super::usage_only::handle(&state.paths, params)? {
        super::usage_only::Handled::Answer(answer) => return Ok(answer),
        super::usage_only::Handled::Changed => {
            let mut list = Map::new();
            list.insert("operation".into(), json!("list"));
            return dispatch(state, &list);
        }
        super::usage_only::Handled::NotMine => {}
    }
    let titlebar_has_accounts = if operation == "titlebar" {
        let db = crate::storage::open_gxserver_database(&state.paths).map_err(store::error)?;
        store::read(&db)?
            .accounts
            .iter()
            .any(|a| a.show_in_titlebar)
    } else {
        true
    };
    let usage_history = (operation == "titlebar" && titlebar_has_accounts).then(|| {
        state
            .accounts
            .history
            .snapshot(crate::agent_data_access::session_scope(&state.paths))
    });
    // CDXC:AgentProviders 2026-09-07 WHY:
    // A manual switch already has a selected saved login and validates its identity locally in launch::command. Polling both providers' usage first could delay the restart by an unrelated network timeout.
    // CDXC:AgentProviders 2026-09-09 WHY:
    // The first titlebar response renders saved identities without waiting for helper discovery or usage network requests. The desktop follows it with a normal usage refresh.
    let cached_titlebar =
        operation == "titlebar" && params.get("cachedOnly").and_then(Value::as_bool) == Some(true);
    // CDXC:AgentProviders 2026-10-01 WHY:
    // Settings > Accounts draws the last reading at once and follows it with the forced refresh it must run on open, instead of showing no accounts until every helper and usage request answers. Before the first reading exists it refreshes as usual, so saved accounts never flash as unavailable.
    let cached_list = operation == "list"
        && params.get("cachedOnly").and_then(Value::as_bool) == Some(true)
        && state.accounts.snapshot().fetched_at.is_some();
    // CDXC:Coordinators 2026-11-22 WHY:
    // `ghostex coordinator status` prints how much room each agent has left on every call, so it
    // reads the roster as kept (the sidebar's and Settings' last reading, `usageUpdatedAt` on each
    // row) and never makes a coordinator's status wait on Anthropic's or OpenAI's usage endpoints.
    let cached_roster =
        operation == "roster" && params.get("cachedOnly").and_then(Value::as_bool) == Some(true);
    // Usage discovery skips the logins the user turned off, so a fresh gxserver reads the
    // registry before its first poll.
    if !store::loaded() {
        if let Ok(db) = crate::storage::open_gxserver_database(&state.paths) {
            let _ = store::read(&db);
        }
    }
    // A CLI sign-in (`ghostex account-login`) registers through this operation too: clear any
    // expired-login mark and drop the 15-second snapshot cache before refreshing so the freshly
    // saved slot is read as ready right away (GitHub #1311).
    if operation == "register" && params.get("signedIn").and_then(Value::as_bool) == Some(true) {
        if let (Ok(provider), Ok(selector)) = (provider_param(params), required(params, "selector"))
        {
            let db = crate::storage::open_gxserver_database(&state.paths).map_err(store::error)?;
            super::login_expired::signed_in(state, &db, provider, selector)?;
        }
        state.accounts.invalidate();
    }
    let mut snapshot = if matches!(
        operation,
        "select"
            | "setTitlebar"
            | "dismissSwitch"
            | "retryNow"
            | "continueWithModel"
            | "cancelQueuedSwitch"
    ) || !titlebar_has_accounts
        || cached_titlebar
        || cached_list
        || cached_roster
    {
        state.accounts.snapshot()
    } else {
        state.accounts.refresh(
            &state.paths.home_dir,
            params.get("refresh").and_then(Value::as_bool) == Some(true) || operation == "register",
        )
    };
    // CDXC:AgentProviders 2026-10-23 WHY:
    // The four read operations change nothing, so they no longer queue behind `mutations`: a switch restarting a session holds it for seconds, and every open chat's 30-second `session` poll and the titlebar's read used to wait that out.
    let read_only = matches!(operation, "list" | "roster" | "session" | "titlebar");
    let _gate = if read_only {
        None
    } else {
        Some(state.accounts.mutation_gate())
    };
    let db = crate::storage::open_gxserver_database(&state.paths).map_err(store::error)?;
    let repository = DomainRepository::new(&db, &state.metadata.server_id);
    let mut registry = store::read(&db)?;
    let mut changed_sessions = Vec::new();
    match operation {
        "list" | "roster" | "session" | "titlebar" => {
            register_discovered(state, &db, &mut registry, &snapshot)?;
        }
        // CDXC:AgentProviders 2026-09-08 DECISION: Starring a saved account pins its own usage button before extensions in the titlebar; multiple Claude and Codex accounts can be pinned independently.
        "setTitlebar" => {
            let id = required(params, "id")?;
            let shown = params
                .get("shown")
                .and_then(Value::as_bool)
                .ok_or_else(|| {
                    DomainStateError::bad_request(
                        "Choose whether to show this account in the titlebar.",
                    )
                })?;
            let account = registry
                .accounts
                .iter_mut()
                .find(|a| a.id == id)
                .ok_or_else(|| DomainStateError::not_found("Account not found."))?;
            account.show_in_titlebar = shown;
            store::write(&db, &registry)?;
        }
        // The Enabled switch in Settings > Accounts (CDXC:AgentProviders 2026-10-14 on `SavedAccount::user_disabled`). Turning an account back on reads its usage and sign-in state again at once.
        "setEnabled" => {
            let id = required(params, "id")?;
            let enabled = params
                .get("enabled")
                .and_then(Value::as_bool)
                .ok_or_else(|| {
                    DomainStateError::bad_request("Choose whether this account is enabled.")
                })?;
            let account = registry
                .accounts
                .iter_mut()
                .find(|a| a.id == id)
                .ok_or_else(|| DomainStateError::not_found("Account not found."))?;
            account.user_disabled = !enabled;
            store::write(&db, &registry)?;
            if !enabled {
                changed_sessions.extend(super::queued_switch::drop_for_account(
                    &repository,
                    id,
                    super::queued_switch::TURNED_OFF,
                )?);
            }
            state.accounts.invalidate();
            snapshot = state.accounts.refresh(&state.paths.home_dir, true);
            // Turn on from a session's every-account-full card (limit_wait.rs `describe`): the
            // session's wait tries again now instead of at its next attempt.
            if enabled && params.contains_key("sessionId") {
                let session = get_session(&repository, params)?;
                let mut runtime = session["runtimeSettings"]
                    .as_object()
                    .cloned()
                    .unwrap_or_default();
                if let Some(recovery) = runtime.get_mut("accountRecovery").filter(|r| {
                    r["status"] == "waiting" && r["reason"] == super::limit_wait::NO_ROOM
                }) {
                    recovery["nextAttemptAt"] = json!(chrono::Utc::now().to_rfc3339());
                    update_session(&repository, &session, runtime)?;
                    state.accounts.recovery.wake(
                        required(params, "projectId")?,
                        required(params, "sessionId")?,
                    );
                }
            }
        }
        // Usage > Limits' cards moved by the user (limits_order.rs).
        "setLimitsOrder" => {
            super::limits_order::set(&mut registry, params)?;
            store::write(&db, &registry)?;
        }
        // "Don't use on <computer>" and its Undo, from a usage popup or the phone's Usage pane
        // (`SavedAccount::sign_in_ignored`).
        "setSignInIgnored" => {
            let id = required(params, "id")?;
            let ignored = params
                .get("ignored")
                .and_then(Value::as_bool)
                .ok_or_else(|| {
                    DomainStateError::bad_request("Choose whether to hide this sign-in warning.")
                })?;
            let account = registry
                .accounts
                .iter_mut()
                .find(|a| a.id == id)
                .ok_or_else(|| DomainStateError::not_found("Account not found."))?;
            account.sign_in_ignored = ignored;
            store::write(&db, &registry)?;
        }
        // CDXC:AgentProviders 2026-09-08 DECISION: Settings can exchange two account slots through cswap or xswap. Defaults and session bindings follow account identity, and cached launch plans must be regenerated for the new slot.
        "swapSlots" => {
            // Swapping runs Claude Swap or Codex Swap on the saved sign-ins (CDXC:AgentDataAccess
            // 2026-11-29 in agent_data_access.rs).
            if !crate::agent_data_access::sign_ins_allowed() {
                return Err(DomainStateError {
                    code: "forbidden",
                    message: crate::agent_data_access::SIGN_INS_NOT_ALLOWED.to_string(),
                });
            }
            let first = registry
                .accounts
                .iter()
                .find(|a| a.id == required(params, "firstId").unwrap_or(""))
                .cloned()
                .ok_or_else(|| DomainStateError::bad_request("Choose the first account."))?;
            let second = registry
                .accounts
                .iter()
                .find(|a| a.id == required(params, "secondId").unwrap_or(""))
                .cloned()
                .ok_or_else(|| DomainStateError::bad_request("Choose the second account."))?;
            if first.provider != second.provider || first.id == second.id {
                return Err(DomainStateError::bad_request(
                    "Choose two different accounts of the same provider.",
                ));
            }
            launch::command(&state.paths.home_dir, &first)?;
            launch::command(&state.paths.home_dir, &second)?;
            let binary = helpers::executable(&state.paths.home_dir, first.provider.helper())
                .ok_or_else(|| {
                    DomainStateError::bad_request(format!(
                        "Install {} in Settings > Accounts first.",
                        helpers::tool_label(first.provider.helper())
                    ))
                })?;
            let output = crate::platform::process::background_command(binary)
                .args(["swap", &first.selector, &second.selector])
                .stdin(std::process::Stdio::null())
                .output()
                .map_err(store::error)?;
            if !output.status.success() {
                return Err(DomainStateError::bad_request("Couldn't swap these two accounts. For Claude, stop sessions using either account first, then try again."));
            }
            state.accounts.invalidate();
            snapshot = state.accounts.refresh(&state.paths.home_dir, true);
            for saved in &mut registry.accounts {
                if saved.id == first.id {
                    saved.selector = second.selector.clone();
                } else if saved.id == second.id {
                    saved.selector = first.selector.clone();
                }
            }
            store::write(&db, &registry)?;
            for session in repository.list_sessions(None)? {
                if let Some(saved) = registry.accounts.iter().find(|a| {
                    session
                        .pointer("/runtimeSettings/accountId")
                        .and_then(Value::as_str)
                        == Some(a.id.as_str())
                        && (a.id == first.id || a.id == second.id)
                }) {
                    let mut runtime = session["runtimeSettings"]
                        .as_object()
                        .cloned()
                        .unwrap_or_default();
                    launch::assign(
                        &mut runtime,
                        saved,
                        launch::command(&state.paths.home_dir, saved)?,
                    )?;
                    let mut settings = session["launchSettings"]
                        .as_object()
                        .cloned()
                        .unwrap_or_default();
                    for key in ["agentLaunchPlan", "agentResumePlan", "agentCommand"] {
                        settings.remove(key);
                    }
                    if super::drafts::needs_fresh_launch(&session) {
                        let project = repository
                            .get_project(session["projectId"].as_str().unwrap_or(""))?
                            .ok_or_else(|| DomainStateError::not_found("Project not found."))?;
                        super::drafts::rebuild_launch(
                            &repository,
                            &project,
                            &session,
                            &mut runtime,
                            &mut settings,
                        )?;
                    }
                    repository.update_session(json!({"projectId":session["projectId"],"sessionId":session["sessionId"],"runtimeSettings":runtime,"launchSettings":settings}).as_object().unwrap())?;
                    changed_sessions.push(session);
                }
            }
        }
        "register" => {
            let provider = provider_param(params)?;
            let selector = required(params, "selector")?;
            if params.get("shareHistory").and_then(Value::as_bool) != Some(true) {
                return Err(DomainStateError::bad_request(
                    "Enable shared conversations before adding this account.",
                ));
            }
            let found = snapshot
                .accounts
                .iter()
                .find(|a| a.provider == provider && a.selector == selector)
                .ok_or_else(|| {
                    DomainStateError::bad_request("Refresh the saved accounts list first.")
                })?;
            if found.status != "ready" || found.identity.is_empty() {
                return Err(DomainStateError::bad_request(
                    "Sign in to this account before adding it.",
                ));
            }
            let id = account_id(found);
            if params
                .get("id")
                .and_then(Value::as_str)
                .is_some_and(|expected| expected != id)
            {
                return Err(DomainStateError::bad_request("This slot now contains a different login. Sign in to the original account or add the new login separately."));
            }
            registry.removed_accounts.retain(|removed| removed != &id);
            let reconnecting = registry.accounts.iter().any(|a| a.id == id);
            if let Some(saved) = registry.accounts.iter_mut().find(|a| a.id == id) {
                saved.selector = found.selector.clone();
                // An account that came from another computer is signed in here now.
                saved.synced = None;
                // Signed in here again: its warning speaks again when it next signs out.
                saved.sign_in_ignored = false;
                // Signing in again is the user saying the login works now.
                if saved.disabled.take().is_some() {
                    saved.eligible = true;
                }
            }
            if !reconnecting {
                if registry.accounts.len() >= 50 {
                    return Err(DomainStateError::bad_request(
                        "At most 50 accounts can be registered.",
                    ));
                }
                registry.accounts.push(new_saved_account(found));
            }
            store::write(&db, &registry)?;
            if reconnecting {
                let account = registry.accounts.iter().find(|a| a.id == id).unwrap();
                let command = launch::command(&state.paths.home_dir, account)?;
                for session in repository.list_sessions(None)? {
                    if session
                        .pointer("/runtimeSettings/accountId")
                        .and_then(Value::as_str)
                        != Some(id.as_str())
                    {
                        continue;
                    }
                    let mut runtime = session["runtimeSettings"]
                        .as_object()
                        .cloned()
                        .unwrap_or_default();
                    launch::assign(&mut runtime, account, command.clone())?;
                    let mut settings = session["launchSettings"]
                        .as_object()
                        .cloned()
                        .unwrap_or_default();
                    for key in ["agentLaunchPlan", "agentResumePlan", "agentCommand"] {
                        settings.remove(key);
                    }
                    if super::drafts::needs_fresh_launch(&session) {
                        let project = repository
                            .get_project(session["projectId"].as_str().unwrap_or(""))?
                            .ok_or_else(|| DomainStateError::not_found("Project not found."))?;
                        super::drafts::rebuild_launch(
                            &repository,
                            &project,
                            &session,
                            &mut runtime,
                            &mut settings,
                        )?;
                    }
                    repository.update_session(json!({"projectId":session["projectId"],"sessionId":session["sessionId"],"runtimeSettings":runtime,"launchSettings":settings}).as_object().unwrap())?;
                    changed_sessions.push(session);
                }
            }
        }
        "update" => {
            let id = required(params, "id")?;
            let name = required(params, "name")?.trim();
            let color = required(params, "color")?;
            if name.chars().count() > 80 || color_hex(color).is_none() {
                return Err(DomainStateError::bad_request(
                    "Choose a name up to 80 characters and one of the account colors.",
                ));
            }
            let eligible = params
                .get("eligible")
                .and_then(Value::as_bool)
                .ok_or_else(|| DomainStateError::bad_request("Account eligibility is required."))?;
            let account = registry
                .accounts
                .iter_mut()
                .find(|a| a.id == id)
                .ok_or_else(|| DomainStateError::not_found("Account not found."))?;
            if let Some(indicator) = params.get("indicator") {
                let indicator = indicator.as_str().ok_or_else(|| DomainStateError::bad_request("Enter up to two letters or numbers, or - to hide the account indicator."))?.trim();
                if !indicator.is_empty()
                    && indicator != "-"
                    && (indicator.chars().count() > 2
                        || !indicator.chars().all(char::is_alphanumeric))
                {
                    return Err(DomainStateError::bad_request(
                        "Enter up to two letters or numbers, or - to hide the account indicator.",
                    ));
                }
                account.indicator = indicator.into();
            }
            let renamed = account.name != name || account.color != color;
            account.name = name.into();
            account.color = color.into();
            account.eligible = eligible;
            if eligible {
                account.disabled = None;
            }
            store::write(&db, &registry)?;
            // Sessions carry only the name and color; an indicator or switching edit leaves them alone.
            let sessions = if renamed {
                repository.list_sessions(None)?
            } else {
                Vec::new()
            };
            for session in sessions {
                if session
                    .pointer("/runtimeSettings/accountId")
                    .and_then(Value::as_str)
                    == Some(id)
                {
                    let mut runtime = session["runtimeSettings"]
                        .as_object()
                        .cloned()
                        .unwrap_or_default();
                    runtime.insert("accountName".into(), json!(name));
                    runtime.insert("accountColor".into(), json!(color));
                    update_session(&repository, &session, runtime)?;
                    changed_sessions.push(session);
                }
            }
        }
        "remove" => {
            let id = required(params, "id")?;
            changed_sessions.extend(super::queued_switch::drop_for_account(
                &repository,
                id,
                super::queued_switch::REMOVED,
            )?);
            registry.accounts.retain(|a| a.id != id);
            if !registry
                .removed_accounts
                .iter()
                .any(|removed| removed == id)
            {
                registry.removed_accounts.push(id.to_string());
            }
            registry.new_session_accounts.retain(
                |_, c| !matches!(c, NewSessionAccount::Pinned { id: pinned } if pinned == id),
            );
            registry.last_used_accounts.retain(|_, v| v != id);
            store::write(&db, &registry)?;
        }
        "defaultAccount" => {
            let provider = provider_param(params)?;
            let choice: NewSessionAccount =
                serde_json::from_value(params.get("choice").cloned().unwrap_or(Value::Null))
                    .map_err(|_| {
                        DomainStateError::bad_request("Choose how new sessions pick their account.")
                    })?;
            if let NewSessionAccount::Pinned { id } = &choice {
                if id.starts_with(super::hub::launch::ACCOUNT_PREFIX) {
                    if !super::hub::launch::pinnable(&state.paths, id) {
                        return Err(DomainStateError::bad_request(
                            "That hub was removed. Choose another place for new sessions.",
                        ));
                    }
                } else if !registry
                    .accounts
                    .iter()
                    .any(|a| a.id == *id && a.provider == provider)
                {
                    return Err(DomainStateError::bad_request(
                        "Choose a registered account for this provider.",
                    ));
                }
            }
            if choice == NewSessionAccount::Auto {
                registry.new_session_accounts.remove(&provider);
            } else {
                registry.new_session_accounts.insert(provider, choice);
            }
            store::write(&db, &registry)?;
        }
        "defaults" => {
            let provider = provider_param(params)?;
            let policy: Policy =
                serde_json::from_value(params.get("policy").cloned().unwrap_or(Value::Null))
                    .map_err(|_| DomainStateError::bad_request("Invalid continuation settings."))?;
            registry.defaults.insert(provider, policy);
            store::write(&db, &registry)?;
            state.accounts.recovery.wake_all();
        }
        // CDXC:AgentProviders 2026-10-04 DECISION:
        // User: the "Couldn't complete the switch" card stuck on screen needs "a close button top right of the modal". Closing a failed switch marks it `cancelled` in the session itself, so it stays closed on reload, on every client and after a restart; Retry and later switches are untouched.
        "dismissSwitch" => {
            let session = get_session(&repository, params)?;
            if session
                .pointer("/runtimeSettings/accountSwitch/phase")
                .and_then(Value::as_str)
                == Some("failed")
            {
                let mut runtime = session["runtimeSettings"]
                    .as_object()
                    .cloned()
                    .unwrap_or_default();
                super::switch_progress::set_phase(&mut runtime, "cancelled", None);
                update_session(&repository, &session, runtime)?;
                changed_sessions.push(session);
            }
        }
        "retryNow" => {
            let session = get_session(&repository, params)?;
            super::recovery::retry_now(state, &repository, &db, &session)?;
            changed_sessions.push(session);
        }
        // The chat's Cancel switch on a switch waiting for the task to finish, and Close on one
        // that could not happen (queued_switch.rs).
        "cancelQueuedSwitch" => {
            let session = get_session(&repository, params)?;
            if super::queued_switch::clear(&repository, &session)? {
                changed_sessions.push(session);
            }
        }
        // A Claude cloud session keeps its account in its cloud record and runs no local agent
        // (claude_cloud/account_pick.rs).
        "select"
            if get_session(&repository, params)?
                .pointer("/runtimeSettings/claudeCloud")
                .is_some_and(Value::is_object) =>
        {
            let session = get_session(&repository, params)?;
            if let Some(selected) = crate::claude_cloud::select_cloud_account(
                state,
                &db,
                &repository,
                &session,
                required(params, "accountId")?,
            ) {
                selected?;
            }
        }
        // The limit card's "Continue with Opus 5.5 on ST" (model_fallback.rs): the model and
        // account it offered, which the session switches to together and continues on.
        "continueWithModel" => {
            let session = get_session(&repository, params)?;
            let project = repository
                .get_project(required(params, "projectId")?)?
                .ok_or_else(|| DomainStateError::not_found("Project not found."))?;
            super::model_fallback::chosen(
                state,
                &repository,
                &registry,
                &snapshot,
                &project,
                &session,
                params,
            )?;
            changed_sessions.push(session);
        }
        "sessionPolicy"
        | "select"
        | "stopRecovery"
        | "resumeRecovery"
        | "compactFirst"
        | "acknowledgeLimitWait" => {
            let session = get_session(&repository, params)?;
            let project = repository
                .get_project(required(params, "projectId")?)?
                .ok_or_else(|| DomainStateError::not_found("Project not found."))?;
            let provider = launch::provider(&project, &session).ok_or_else(|| {
                DomainStateError::bad_request(
                    "Accounts are available for Claude and Codex sessions.",
                )
            })?;
            let mut runtime = session["runtimeSettings"]
                .as_object()
                .cloned()
                .unwrap_or_default();
            if operation == "sessionPolicy" {
                let policy = params.get("policy").cloned().unwrap_or(Value::Null);
                if !policy.is_null() {
                    serde_json::from_value::<Policy>(policy.clone()).map_err(|_| {
                        DomainStateError::bad_request("Invalid continuation settings.")
                    })?;
                }
                runtime.insert("accountPolicyOverride".into(), policy);
                runtime.remove("accountRecoverySuppressed");
                // Starts recovery over; a failed episode keeps its marker, and an error the new
                // settings stop retrying is announced once (CDXC:Notifications 2026-10-31 in
                // api_errors.rs).
                super::api_errors::save_settings(state, &repository, &session, runtime)?;
            } else if operation == "compactFirst" {
                // The Compact first checkbox on a limit card a restart paused
                // (CDXC:AgentProviders 2026-11-14 in server/src/carry_on_compaction.rs).
                let checked = params.get("checked").and_then(Value::as_bool) == Some(true);
                let mut recovery = runtime
                    .get("accountRecovery")
                    .cloned()
                    .unwrap_or(Value::Null);
                if recovery["status"] != "paused" {
                    return Err(DomainStateError::bad_request(
                        "This session is not waiting to continue.",
                    ));
                }
                recovery["compactFirst"] = json!(checked);
                if recovery["accountWait"]["compact"].is_object() {
                    recovery["accountWait"]["compact"]["checked"] = json!(checked);
                }
                runtime.insert("accountRecovery".into(), recovery);
                let row = update_session(&repository, &session, runtime)?;
                super::limit_wait::restore(&row);
            } else if operation == "resumeRecovery" {
                // The limit card's Continue on a wait a restart paused (CDXC:AgentProviders
                // 2026-11-14 in recovery.rs, Q3228): the wait goes on as if the restart had not
                // happened, due now, so the next pass continues it or waits for the reset again.
                let mut recovery = runtime
                    .get("accountRecovery")
                    .cloned()
                    .unwrap_or(Value::Null);
                if recovery["status"] != "paused" {
                    return Err(DomainStateError::bad_request(
                        "This session is not waiting to continue.",
                    ));
                }
                let now = chrono::Utc::now().to_rfc3339();
                recovery["status"] = json!("waiting");
                recovery["reason"] = json!("Continuing after the usage limit.");
                recovery["attempt"] = json!(0);
                recovery["nextAttemptAt"] = json!(now);
                recovery["updatedAt"] = json!(now);
                if let Some(fields) = recovery.as_object_mut() {
                    fields.remove("accountWait");
                }
                runtime.insert("accountRecovery".into(), recovery);
                runtime.remove("accountRecoverySuppressed");
                update_session(&repository, &session, runtime)?;
                state.accounts.recovery.wake(
                    required(params, "projectId")?,
                    required(params, "sessionId")?,
                );
            } else if operation == "acknowledgeLimitWait" {
                super::limit_wait::acknowledge(state, &repository, provider, &session)?;
            } else if operation == "stopRecovery" {
                runtime.remove("accountRecovery");
                runtime.insert("accountRecoverySuppressed".into(), json!(true));
                super::switch_progress::set_phase(&mut runtime, "cancelled", None);
                update_session(&repository, &session, runtime)?;
                crate::session_chat_send::cancel_session_chat_sends(
                    required(params, "projectId")?,
                    required(params, "sessionId")?,
                );
            } else {
                // `force` (accounts/cli.rs) lets the in-place restart interrupt the turn and continues it with ".".
                let working = crate::presentation::presentation_activity(
                    &session,
                    &chrono::Utc::now().to_rfc3339(),
                ) == "working";
                // A turn stopped on a usage limit switches as forced: a Codex can sleep inside its
                // turn on the provider's Retry-After with its hooks still saying working
                // (CDXC:Coordinators 2026-11-17 in coordinators/state.rs), and switching is how it
                // gets going again (its card's or its coordinator's "Use <account>").
                let force = params.get("force").and_then(Value::as_bool) == Some(true)
                    || working && super::reset_used::waits_at_usage_limit(state, &session);
                // `whenIdle` (the chat's "Switch when finished", queued_switch.rs): a busy session
                // keeps working and switches once its task ends. Without it nothing changes for
                // older clients and the CLI.
                let when_idle = params.get("whenIdle").and_then(Value::as_bool) == Some(true);
                if !force && working && when_idle {
                    super::queued_switch::queue(
                        &repository,
                        &registry,
                        &snapshot,
                        provider,
                        &session,
                        required(params, "accountId")?,
                    )?;
                    super::queued_switch::spawn_waiter(
                        state,
                        required(params, "projectId")?,
                        required(params, "sessionId")?,
                    );
                } else {
                    if !force && working {
                        return Err(DomainStateError::bad_request(
                            "Stop the current turn before switching accounts.",
                        ));
                    }
                    // A switch picked now replaces one waiting for the task to finish.
                    super::queued_switch::clear(&repository, &session)?;
                    select(
                        state,
                        &repository,
                        &registry,
                        &snapshot,
                        &project,
                        &session,
                        Some(required(params, "accountId")?),
                        if force && session["lifecycleState"].as_str() == Some("running") {
                            SwitchSource::Forced
                        } else {
                            SwitchSource::Manual
                        },
                    )?;
                    // The switch may have marked the account it left as needing sign-in (login_expired.rs), so the writes below start from the stored list.
                    registry = store::read(&db)?;
                    // Choosing a disabled account by hand is the user saying it works again (disabled.rs); otherwise the next send would move the session straight off it.
                    let chosen = required(params, "accountId")?;
                    if let Some(account) = registry
                        .accounts
                        .iter_mut()
                        .find(|a| a.id == chosen && a.disabled.is_some())
                    {
                        account.disabled = None;
                        account.eligible = true;
                        store::write(&db, &registry)?;
                    }
                    let selected = get_session(&repository, params)?;
                    if selected
                        .pointer("/runtimeSettings/accountSwitchAttempt")
                        .is_none()
                    {
                        registry
                            .last_used_accounts
                            .insert(provider, required(params, "accountId")?.to_string());
                        store::write(&db, &registry)?;
                    }
                }
            }
            // `limit_wait::acknowledge` already published every mutated session; avoid re-publishing
            // the stale pre-mutation `session` snapshot here.
            if operation != "acknowledgeLimitWait" {
                changed_sessions.push(session);
            }
        }
        _ => return Err(DomainStateError::bad_request("Unknown account operation.")),
    }
    for session in changed_sessions {
        publish(state, &repository, &session)?;
    }
    let mut value = state_value(
        &repository,
        &registry,
        &snapshot,
        &state.paths.home_dir,
        params,
    )?;
    // The saved Limits order (limits_order.rs). New and optional: older clients ignore it, and a
    // client only offers moving cards when its computer answers it.
    if matches!(operation, "list" | "titlebar" | "setLimitsOrder") {
        value["limitsOrder"] = json!(registry.limits_order);
    }
    if operation == "roster" {
        super::cli::roster(
            &repository,
            &registry,
            &snapshot,
            &mut value,
            params.get("allSessions").and_then(Value::as_bool) == Some(true),
        )?;
    }
    // The Antigravity, Cursor and Copilot accounts, which only show usage (accounts/usage_only/).
    // CDXC:Coordinators 2026-11-22 DECISION:
    // User: "coordinators must never burn all the user's usage and get stuck" after every Claude
    // account hit its weekly limit while Antigravity sat at 0% used. `roster` (`ghostex accounts`,
    // the room summary in `ghostex coordinator status`) answers them too, so a coordinator sees
    // every agent's room in one read, not only Claude's and Codex's.
    if matches!(operation, "list" | "titlebar" | "session" | "roster") {
        let wait = match (operation, params.get("refresh").and_then(Value::as_bool)) {
            ("list" | "roster", Some(true)) => super::usage_only::Wait::Always,
            ("list", _) if !cached_list => super::usage_only::Wait::FirstRead,
            ("roster", _) if !cached_roster => super::usage_only::Wait::FirstRead,
            _ => super::usage_only::Wait::Never,
        };
        let user_asked = params
            .get(super::usage_only::USER_ASKED)
            .and_then(Value::as_bool)
            == Some(true);
        value["usageAccounts"] = json!(super::usage_only::rows(
            &state.paths,
            operation == "titlebar",
            wait,
            user_asked
        ));
        // What this computer's Add account offers of them, for the phone's Accounts screen
        // (usage_only::offered_here). New and optional: older phones ignore it.
        if operation == "list" {
            value["usageProvidersOffered"] = json!(super::usage_only::offered_here());
        }
        // CLIProxyAPI hubs and the accounts each pools (accounts/hub/), only while its extension is
        // on (the key is left out while it is off): Settings lists them and the New Thread picker
        // offers On the hub from `list`.
        if operation == "list" && super::hub::enabled(&state.paths) {
            value["cliproxyHubs"] = json!(super::hub::rows(&state.paths, wait));
        }
        // Their accounts' meters at the bottom of the sidebar (hub/sidebar.rs).
        if operation == "titlebar" && super::hub::enabled(&state.paths) {
            value["hubAccounts"] = json!(super::hub::sidebar::titlebar_rows(&state.paths));
        }
    }
    if usage_history.is_some() {
        value["usageHistory"] = state
            .accounts
            .history
            .snapshot(crate::agent_data_access::session_scope(&state.paths));
        value["accountCounts"] = json!({
            "claude": registry.accounts.iter().filter(|a| a.provider == Provider::Claude).count(),
            "codex": registry.accounts.iter().filter(|a| a.provider == Provider::Codex).count(),
        });
    }
    Ok(value)
}
/// Registers ready `cswap`/`xswap` logins that are not yet in `registry.accounts` and were not
/// explicitly removed by the user (`removed_accounts`), using the same `new_saved_account` path as
/// Settings > Accounts.
///
/// CDXC:AgentProviders 2026-12-07 WHY:
/// GitHub #1311: accounts saved from the command line (`xswap add --login`, `cswap add`, or
/// `ghostex account-login` when gxserver was not running) stayed `registered: false`, "not added
/// in Settings", so Settings > Accounts showed "No accounts added" and `ghostex create-agent
/// --account` refused them. Recording explicit removals in `removed_accounts` lets discovery
/// register CLI-saved logins automatically without bringing back an account the user removed.
fn has_unregistered_ready(registry: &Registry, snapshot: &Snapshot) -> bool {
    if registry.accounts.len() >= 50 {
        return false;
    }
    snapshot.accounts.iter().any(|found| {
        found.status == "ready" && !found.identity.is_empty() && {
            let id = account_id(found);
            !registry.accounts.iter().any(|a| a.id == id)
                && !registry
                    .removed_accounts
                    .iter()
                    .any(|removed| removed == &id)
        }
    })
}

fn register_discovered(
    state: &AppState,
    db: &rusqlite::Connection,
    registry: &mut Registry,
    snapshot: &Snapshot,
) -> Result<(), DomainStateError> {
    if !crate::agent_data_access::sign_ins_allowed() || !has_unregistered_ready(registry, snapshot)
    {
        return Ok(());
    }
    let _gate = state.accounts.mutation_gate();
    let mut current = store::read(db)?;
    let mut changed = false;
    for found in &snapshot.accounts {
        if current.accounts.len() >= 50 {
            break;
        }
        if found.status != "ready" || found.identity.is_empty() {
            continue;
        }
        let id = account_id(found);
        if current.accounts.iter().any(|a| a.id == id)
            || current
                .removed_accounts
                .iter()
                .any(|removed| removed == &id)
        {
            continue;
        }
        current.accounts.push(new_saved_account(found));
        changed = true;
    }
    if changed {
        store::write(db, &current)?;
        *registry = current;
    }
    Ok(())
}

pub(crate) fn get_session(
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    repository
        .get_session(
            required(params, "projectId")?,
            required(params, "sessionId")?,
        )?
        .ok_or_else(|| DomainStateError::not_found("Session not found."))
}
pub(crate) fn update_session(
    repository: &DomainRepository<'_>,
    session: &Value,
    runtime: Map<String, Value>,
) -> Result<Value, DomainStateError> {
    repository.update_session(&json!({"projectId":session["projectId"],"sessionId":session["sessionId"],"runtimeSettings":runtime}).as_object().unwrap().clone())
}
/// Writes only `members` of the session's runtime settings, as `runtime` has them (removed where it
/// has none), onto the row as stored now. The row is read after SQLite's writer is reserved, so the
/// members other writers stored since the caller read the session (a hook's activity and question
/// card, a published question) stay; inside a caller's transaction the caller holds that reservation.
pub(crate) fn update_session_members(
    repository: &DomainRepository<'_>,
    session: &Value,
    runtime: &Map<String, Value>,
    members: &[&str],
) -> Result<Value, DomainStateError> {
    write_session_members(repository, session, runtime, members, Map::new())
}
/// `update_session_members` for the members `runtime` changed relative to the session it was built
/// from (added, changed or removed), with the other session fields in `other` (an account switch's
/// `launchSettings`) written in the same update.
pub(crate) fn update_session_changes(
    repository: &DomainRepository<'_>,
    session: &Value,
    runtime: &Map<String, Value>,
    other: Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let before = session["runtimeSettings"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let mut members: Vec<&str> = before
        .keys()
        .chain(runtime.keys())
        .map(String::as_str)
        .filter(|member| before.get(*member) != runtime.get(*member))
        .collect();
    members.sort_unstable();
    members.dedup();
    write_session_members(repository, session, runtime, &members, other)
}
fn write_session_members(
    repository: &DomainRepository<'_>,
    session: &Value,
    runtime: &Map<String, Value>,
    members: &[&str],
    other: Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let own = repository.db.is_autocommit();
    if own {
        repository
            .db
            .execute_batch("BEGIN IMMEDIATE")
            .map_err(store::error)?;
    }
    let written = repository
        .get_session(
            session["projectId"].as_str().unwrap_or_default(),
            session["sessionId"].as_str().unwrap_or_default(),
        )
        .and_then(|row| row.ok_or_else(|| DomainStateError::not_found("Session not found.")))
        .and_then(|row| {
            let mut current = row["runtimeSettings"]
                .as_object()
                .cloned()
                .unwrap_or_default();
            for member in members {
                match runtime.get(*member) {
                    Some(value) => current.insert((*member).to_string(), value.clone()),
                    None => current.remove(*member),
                };
            }
            let mut params = other;
            params.insert("projectId".into(), row["projectId"].clone());
            params.insert("sessionId".into(), row["sessionId"].clone());
            params.insert("runtimeSettings".into(), Value::Object(current));
            repository.update_session(&params)
        });
    if own {
        let end = match written {
            Ok(_) => repository.db.execute_batch("COMMIT").map_err(store::error),
            Err(_) => Ok(()),
        };
        if written.is_err() || end.is_err() {
            let _ = repository.db.execute_batch("ROLLBACK");
        }
        end?;
    }
    written
}
pub(crate) fn publish(
    state: &AppState,
    repository: &DomainRepository<'_>,
    session: &Value,
) -> Result<(), DomainStateError> {
    super::switch_progress::publish(state, session);
    crate::server::schedule_presentation_session_delta(
        state,
        repository.db,
        repository,
        session["projectId"].as_str().unwrap_or(""),
        session["sessionId"].as_str().unwrap_or(""),
    )
}
/// Why a session on its own login cannot be switched (see `launch::session_uses_own_login`).
pub(crate) const OWN_LOGIN_SWITCH_REFUSED: &str =
    "This agent uses its own login, set in its command, so Ghostex doesn't switch its account.";
/// The saved account a session of `provider` may switch to now, or why not: a manual pick and a
/// switch queued for the end of the task (queued_switch.rs) refuse the same accounts.
pub(crate) fn switch_target<'a>(
    registry: &'a Registry,
    snapshot: &Snapshot,
    provider: Provider,
    id: &str,
) -> Result<&'a SavedAccount, DomainStateError> {
    let account = registry
        .accounts
        .iter()
        .find(|a| a.id == id && a.provider == provider)
        .ok_or_else(|| {
            DomainStateError::bad_request("Choose a registered account for this provider.")
        })?;
    if account.user_disabled {
        return Err(DomainStateError::bad_request(
            "This account is turned off in Settings > Accounts. Turn it on there to switch to it.",
        ));
    }
    if !snapshot.accounts.iter().any(|a| {
        a.provider == provider
            && a.selector == account.selector
            && a.identity == account.identity
            && a.status == "ready"
    }) {
        return Err(DomainStateError::bad_request(
            "This account needs to be reconnected first.",
        ));
    }
    Ok(account)
}
pub(crate) fn select(
    state: &AppState,
    repository: &DomainRepository<'_>,
    registry: &Registry,
    snapshot: &Snapshot,
    project: &Value,
    session: &Value,
    id: Option<&str>,
    source: SwitchSource,
) -> Result<(), DomainStateError> {
    crate::agentbox::refuse_for_agentbox_session(session, "Switching the account")?;
    let provider = launch::provider(project, session)
        .ok_or_else(|| DomainStateError::bad_request("Unsupported account provider."))?;
    if launch::session_uses_own_login(provider, session) {
        return Err(DomainStateError::bad_request(OWN_LOGIN_SWITCH_REFUSED));
    }
    let current = session
        .pointer("/runtimeSettings/accountId")
        .and_then(Value::as_str);
    if session
        .pointer("/runtimeSettings/accountSwitchAttempt")
        .is_some()
        && session
            .pointer("/runtimeSettings/accountRecovery/status")
            .and_then(Value::as_str)
            == Some("retrying")
    {
        return Err(DomainStateError::bad_request(
            "Wait for the current account switch to finish before choosing another account.",
        ));
    }
    let retrying_failed_switch = session
        .pointer("/runtimeSettings/accountSwitch/phase")
        .and_then(Value::as_str)
        == Some("failed")
        && session
            .pointer("/runtimeSettings/accountSwitch/toAccountId")
            .and_then(Value::as_str)
            == id;
    if current == id && !retrying_failed_switch {
        return Ok(());
    }
    if let Some(from) = current.filter(|from| Some(*from) != id) {
        super::login_expired::mark_left_account(state, repository.db, registry, session, from);
    }
    let mut runtime = session["runtimeSettings"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    if let Some(id) = id {
        let account = switch_target(registry, snapshot, provider, id)?;
        // The resumed conversation has to be where the new account's Claude reads it; see conversation_link.rs.
        if provider == Provider::Claude {
            super::conversation_link::bring_claude_conversation(
                &state.paths.home_dir,
                session,
                account,
            )?;
        }
        let command = launch::launch_command(&state.paths.home_dir, account)?;
        launch::assign(&mut runtime, account, command)?;
    } else {
        for k in [
            "accountId",
            "accountName",
            "accountColor",
            "accountProvider",
            "accountCommand",
            "agentCommand",
        ] {
            runtime.remove(k);
        }
        runtime.insert("accountId".into(), Value::Null);
        let base = runtime
            .get("accountBaseCommand")
            .and_then(Value::as_str)
            .unwrap_or(provider.id());
        let command = launch::with_account_command(base, provider, provider.id())?;
        runtime.insert("accountCommand".into(), json!(command));
    }
    // An automatic switch keeps the error episode; one the user picks ends it (api_errors.rs).
    super::api_errors::switch_recovery(&mut runtime, None, source == SwitchSource::Automatic);
    // Every switch hides usage-limit notices from the switch time on, whether or not the cache held one: the resumed CLI repaints the previous login's limit from the transcript, and that replay must never read as the new login's limit. See `suppress_account_usage_notice`.
    let switched_at = chrono::Utc::now();
    runtime.remove("accountSuppressedUsageNotice");
    runtime.insert(
        "accountSuppressedUsageNoticeAt".into(),
        json!(switched_at.to_rfc3339()),
    );
    let was_running = session["lifecycleState"].as_str() == Some("running");
    let mut launch_settings = session["launchSettings"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    for key in ["agentLaunchPlan", "agentResumePlan", "agentCommand"] {
        launch_settings.remove(key);
    }
    // CDXC:Drafts 2026-11-21 WHY: a session with no conversation yet (a draft, a coordinator
    // before Start, an agent that recorded no prompt; agents/no_conversation.rs) has nothing to
    // resume: it gets a fresh launch, without the conversation id its CLI published at start, and
    // switches inside its live pane like an agent change, never through the resume restart.
    let no_conversation = crate::agents::session_has_no_conversation(repository.db, session);
    if no_conversation && !crate::agents::session_is_draft(session) {
        for key in ["agentSessionId", "agentSessionPath"] {
            runtime.remove(key);
        }
    }
    if no_conversation || super::drafts::needs_fresh_launch(session) {
        super::drafts::rebuild_launch(
            repository,
            project,
            session,
            &mut runtime,
            &mut launch_settings,
        )?;
    }
    let reuse_command = if no_conversation {
        super::drafts::prepare_live_switch(repository, session, &mut launch_settings)?
    } else {
        None
    };
    // A running conversation whose daemon is alive restarts in place (see accounts/restart.rs). The plan is resolved from the row as it will be saved, so a session that cannot be resumed is refused before anything changes.
    let restart =
        if was_running && !no_conversation && super::restart::provider_is_live(repository, session)
        {
            let mut planned = session.clone();
            planned["runtimeSettings"] = Value::Object(runtime.clone());
            planned["launchSettings"] = Value::Object(launch_settings.clone());
            Some(super::restart::plan(state, repository, project, &planned)?)
        } else {
            None
        };
    if was_running && !no_conversation && restart.is_none() {
        cycle(state, repository, session, "/api/sleepSession")?;
    }
    let restarting_in_place = restart.is_some();
    if restarting_in_place {
        super::restart::retain_current_account(&mut runtime, session);
    }
    // A retry of a failed switch is the same move: the failed attempt already recorded the target as
    // the session's account once its agent started there, so the card keeps the account the
    // conversation came from.
    let from_account = retrying_failed_switch
        .then(|| {
            session
                .pointer("/runtimeSettings/accountSwitch/fromAccountId")
                .and_then(Value::as_str)
        })
        .flatten()
        .or_else(|| {
            super::session_identity::display_account_id(
                registry,
                provider,
                session,
                &state.paths.home_dir,
            )
        });
    runtime.insert(
        "accountSwitch".into(),
        json!({
            "id": uuid::Uuid::new_v4().to_string(),
            "provider": provider,
            "source": if super::autopilot::switching() { "autopilot" } else if source == SwitchSource::Automatic { "automatic" } else { "manual" },
            "phase": "switching",
            "fromAccountId": from_account,
            "toAccountId": id,
            // When the session left `fromAccountId`; `updatedAt` follows every later phase (recovery::left_account).
            "leftAt": chrono::Utc::now().to_rfc3339(),
            "updatedAt": chrono::Utc::now().to_rfc3339(),
        }),
    );
    // Only what the switch changed, onto the row as stored now (CDXC:Notifications 2026-10-31 in
    // api_errors.rs): a question card or published question stored meanwhile stays.
    let launch_settings = json!({ "launchSettings": launch_settings });
    let updated = update_session_changes(
        repository,
        session,
        &runtime,
        launch_settings.as_object().cloned().unwrap_or_default(),
    )?;
    super::switch_progress::publish(state, &updated);
    if !restarting_in_place {
        crate::session_chat_notice::suppress_account_usage_notice(
            session["projectId"].as_str().unwrap_or_default(),
            session["sessionId"].as_str().unwrap_or_default(),
            switched_at,
        );
    }
    let restart_result = if let Some(command) = reuse_command {
        super::drafts::switch_in_live_provider(state, repository, &updated, &command)
    } else if let Some(plan) = restart {
        super::restart::start(state, repository, &updated, plan, source)
    } else if was_running {
        cycle(state, repository, &updated, "/api/wakeSession")
    } else {
        Ok(())
    };
    if let Err(error) = restart_result {
        super::switch_progress::fail(state, repository, &updated, &error.message);
        return Err(error);
    }
    crate::session_chat_options::forget_session_chat_options(
        state,
        session["projectId"].as_str().unwrap_or(""),
        session["sessionId"].as_str().unwrap_or(""),
    );
    // The in-place restart starts an automatic continuation only after verifying the new login; starting it here would let the dot reach the CLI that is about to exit.
    if !restarting_in_place {
        super::continuation::start(state, repository, session, source)?;
        // An in-place restart refreshes the cards once its new login is verified (restart.rs).
        super::usage_warning::refresh_now(state);
    }
    crate::session_chat_options::session_chat_terminal_notice_publisher(
        state,
        session["projectId"].as_str().unwrap_or_default(),
        session["sessionId"].as_str().unwrap_or_default(),
    )();
    Ok(())
}
pub(crate) fn cycle(
    state: &AppState,
    repository: &DomainRepository<'_>,
    session: &Value,
    path: &str,
) -> Result<(), DomainStateError> {
    let context = crate::zmx::ZmxServerContext {
        auth_token_file: state.paths.auth_token_file.to_string_lossy().into_owned(),
        base_url: format!(
            "http://{}:{}",
            state.config.listeners.local.host, state.config.listeners.local.port
        ),
    };
    let params = json!({"projectId":session["projectId"],"sessionId":session["sessionId"]});
    crate::zmx::dispatch_zmx_lifecycle_endpoint(
        repository,
        path,
        params.as_object().unwrap(),
        &context,
        &crate::agents::read_agent_settings(repository.db)?,
    )
    .map_err(|e| match e {
        crate::zmx::ZmxEndpointError::Domain(e) => e,
        crate::zmx::ZmxEndpointError::DependencyUnavailable(s) => store::error(s),
    })?;
    Ok(())
}
/// CDXC:AgentProviders 2026-09-11 WHY:
/// Account refreshes need binding counts, not hydrated session payloads. Count every lifecycle and project exactly as the full session list did, and exclude non-string account IDs.
fn session_account_counts(
    repository: &DomainRepository<'_>,
) -> Result<HashMap<String, u64>, DomainStateError> {
    let mut statement = repository
        .db
        .prepare_cached(
            "SELECT json_extract(runtimeSettingsJson, '$.accountId'), COUNT(*)
         FROM sessions
         WHERE json_type(runtimeSettingsJson, '$.accountId') = 'text'
         GROUP BY json_extract(runtimeSettingsJson, '$.accountId')",
        )
        .map_err(store::error)?;
    let counts = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, u64>(1)?))
        })
        .map_err(store::error)?
        .collect::<Result<HashMap<_, _>, _>>()
        .map_err(store::error)?;
    Ok(counts)
}
fn state_value(
    repository: &DomainRepository<'_>,
    registry: &Registry,
    snapshot: &Snapshot,
    home: &std::path::Path,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let operation = params.get("operation").and_then(Value::as_str);
    let titlebar = operation == Some("titlebar");
    // CDXC:AgentProviders 2026-10-23 WHY:
    // `sessionCount` is drawn only by Settings > Accounts (`list` and the mutations it sends) and `ghostex accounts` (`roster`). The `session` answer feeds the chat's and the sidebar's account menus, which never read it, and every open chat asks for it every 30 seconds; counting walks every session row's JSON, so `session` skips it as `titlebar` already did.
    let session_counts = if titlebar || operation == Some("session") {
        HashMap::new()
    } else {
        session_account_counts(repository)?
    };
    // Don't allow: no account is read, so `.claude.json` isn't either (the rows are cleared below).
    let sign_ins_allowed = crate::agent_data_access::sign_ins_allowed();
    let include_claude_connectors = sign_ins_allowed && !titlebar && operation != Some("session");
    let mut rows = Vec::new();
    for found in &snapshot.accounts {
        let id = account_id(found);
        let saved = registry.accounts.iter().find(|a| a.id == id);
        let mut row = json!({"id":id,"provider":found.provider,"selector":found.selector,"name":saved.map(|a|a.name.as_str()).unwrap_or(&found.name),"email":found.email,"indicator":saved.map(|a|a.indicator.as_str()).unwrap_or(""),"color":saved.map(|a|a.color.as_str()).unwrap_or("neutral"),"eligible":saved.is_some_and(|a|a.eligible),"registered":saved.is_some(),"showInTitlebar":saved.is_some_and(|a|a.show_in_titlebar&&!a.user_disabled),"userDisabled":saved.is_some_and(|a|a.user_disabled),"signInIgnored":saved.is_some_and(|a|a.sign_in_ignored),"sharedHistory":saved.is_some_and(|a|a.shared_history)||found.shared_history,"disabledReason":saved.and_then(|a|a.disabled.as_ref()).map(|d|d.reason.as_str()),"status":found.status,"usage":found.usage,"resetCredits":found.reset_credits,"resetCreditDetails":found.reset_credit_details,"resetCreditsError":found.reset_credits_error,"usageUpdatedAt":found.usage_updated_at,"usageError":found.usage_error,"usageStale":found.usage_stale,"sessionCount":session_counts.get(&id).copied().unwrap_or(0)});
        // A Codex login's ChatGPT account (workspace), which a hub account's twin check compares.
        if found.provider == Provider::Codex {
            row["workspace"] = json!(super::codex_identity::codex_account_part(&found.identity));
        }
        if include_claude_connectors && found.provider == Provider::Claude {
            row["claudeAiConnectors"] =
                json!(super::claude_connectors::read_account_claude_ai_connectors(
                    home,
                    &found.selector,
                    &found.identity,
                ));
        }
        rows.push(row);
    }
    let loading = titlebar && snapshot.fetched_at.is_none();
    for saved in &registry.accounts {
        if !rows.iter().any(|r| r["id"].as_str() == Some(&saved.id)) {
            let mut row = json!({"id":saved.id,"provider":saved.provider,"selector":saved.selector,"name":saved.name,"email":"","indicator":saved.indicator,"color":saved.color,"eligible":saved.eligible,"registered":true,"showInTitlebar":saved.show_in_titlebar&&!saved.user_disabled,"userDisabled":saved.user_disabled,"signInIgnored":saved.sign_in_ignored,"sharedHistory":saved.shared_history,"status":if saved.user_disabled {"disabled"} else if loading {"loading"} else {"unavailable"},"usage":[],"usageError":if loading || saved.user_disabled {None} else {Some(SAVED_LOGIN_MISSING)},"sessionCount":session_counts.get(&saved.id).copied().unwrap_or(0)});
            // CDXC:SettingsSync 2026-11-07 WHY: an account synced from another computer has no
            // login here; it asks to be signed in on this computer, with the email it came with.
            if let Some(synced) = saved.synced.as_ref().filter(|_| saved.selector.is_empty()) {
                row["email"] = json!(synced.email);
                row["syncedFrom"] = json!(synced.from);
                row["syncedNumber"] = json!(synced.number);
                if !loading && !saved.user_disabled {
                    row["usageError"] = json!(format!("Added from {}. Logins stay on each computer, so sign in here once to use it.", synced.from));
                }
            }
            if include_claude_connectors && saved.provider == Provider::Claude {
                row["claudeAiConnectors"] =
                    json!(super::claude_connectors::read_account_claude_ai_connectors(
                        home,
                        &saved.selector,
                        &saved.identity,
                    ));
            }
            rows.push(row);
        }
    }
    // Don't allow on Settings › Accounts: no account or meter shows anywhere (the sidebar, the chat's
    // Accounts & limits, the phone), since none could be read (CDXC:AgentDataAccess 2026-11-29 in
    // agent_data_access.rs).
    if !sign_ins_allowed {
        rows.clear();
    }
    // The saved logins the user hasn't turned off and that are signed in, shown in the sidebar or
    // not: a CLIProxyAPI hub account that is one of them gets no meter of its own (hub/sidebar.rs).
    let swap_logins: Vec<Value> = rows
        .iter()
        // Signed in: a signed-out Swap login leaves its hub twin's meter showing.
        .filter(|row| {
            row["registered"] == true && row["userDisabled"] != true && row["status"] == "ready"
        })
        .filter(|row| row["email"].as_str().is_some_and(|email| !email.is_empty()))
        .map(|row| json!({"provider": row["provider"], "email": row["email"], "workspace": row["workspace"]}))
        .collect();
    if titlebar {
        rows.retain(|row| row["registered"] == true && row["showInTitlebar"] == true);
    }
    // CDXC:AgentProviders 2026-09-18 DECISION:
    // User: Claude Swap and Codex Swap must work on Windows, under PowerShell and WSL.
    // Supersedes the 2026-09-06 note that Codex Swap installs through Homebrew on macOS and Linux without requiring Cargo: Homebrew stays the macOS and Linux route, but a computer without brew (the usual case inside WSL) was being handed a command it cannot run, so it now gets the source build. Windows uses codex-swap's own installer and needs neither. See Provider::install_command.
    let helper_rows:Vec<_>=[Provider::Claude,Provider::Codex].into_iter().map(|p|json!({"provider":p,"installed":helpers::executable(home,p.helper()).is_some(),"cliInstalled":helpers::executable(home,p.id()).is_some(),"error":snapshot.errors.get(&p),"installCommand":p.install_command(home),"installRunInTerminal":match p{Provider::Claude=>crate::shown_commands::CLAUDE_SWAP_INSTALL,Provider::Codex=>crate::shown_commands::CODEX_SWAP_INSTALL},"loginCommand":p.login_command(),"codexSwapNeedsUpdate":p==Provider::Codex&&super::helper_tools::codex_swap_needs_update_to_add(home)})).collect();
    let mut value = json!({"accounts":rows,"helpers":helper_rows,"defaults":{"claude":registry.defaults.get(&Provider::Claude).cloned().unwrap_or_default(),"codex":registry.defaults.get(&Provider::Codex).cloned().unwrap_or_default()},"defaultAccounts":super::default_account::quick_launch_accounts(registry,snapshot),"newSessionAccounts":registry.new_session_accounts});
    value["swapLogins"] = json!(swap_logins);
    // The names of the hubs New sessions start on is pinned to, also while the CLIProxyAPI
    // extension is off (Settings shows the name, not the pin).
    let paths = crate::paths::get_gxserver_paths(None);
    value["newSessionHubLabels"] = json!(registry
        .new_session_accounts
        .iter()
        .filter_map(|(provider, choice)| match choice {
            NewSessionAccount::Pinned { id } => {
                super::hub::launch::pinned_label(&paths, id).map(|label| (*provider, label))
            }
            _ => None,
        })
        .collect::<std::collections::BTreeMap<_, _>>());
    value["hubFallbackAccounts"] = json!(super::default_account::hub_fallback_accounts(
        registry, snapshot
    ));
    // CDXC:Workspaces 2026-10-09 DECISION:
    // User: the sidebar launcher's highlighted default account shows the workspace's Claude
    // account when the workspace sets one, so what it shows is what launches. A launcher list for a
    // project (`projectId`, no `sessionId`) reports the account `launch::apply_new_session` would
    // pick for a new session there: the workspace's account while it is still registered, else
    // the provider's rule.
    if !params.contains_key("sessionId") {
        if let Some(project) = params
            .get("projectId")
            .and_then(Value::as_str)
            .map(|project_id| repository.get_project(project_id))
            .transpose()?
            .flatten()
        {
            let workspace_accounts = if crate::workspaces::is_config_folder_project(&project) {
                Vec::new()
            } else {
                crate::workspaces::project_claude_account_ids(repository.db, &project)?
            };
            if !workspace_accounts.is_empty() {
                // The pool itself, so `coordinator start-thread` picks a thread's account only
                // from it (ghostex_cli/coordinator/thread_account.rs).
                value["workspaceAccounts"] = json!({ "claude": workspace_accounts });
                let model = super::default_account::launch_model(Provider::Claude, None);
                if let Some(account) = super::default_account::quick_launch_account_from_pool(
                    registry,
                    snapshot,
                    Provider::Claude,
                    &model,
                    &workspace_accounts,
                ) {
                    value["defaultAccounts"]["claude"] = json!(account.id);
                }
            }
        }
    }
    if params.contains_key("sessionId") {
        let session = get_session(repository, params)?;
        let project = repository
            .get_project(required(params, "projectId")?)?
            .ok_or_else(|| DomainStateError::not_found("Project not found."))?;
        if let Some(cloud) = crate::claude_cloud::cloud_session_accounts(&session) {
            value["session"] = cloud;
        } else if let Some(p) = launch::provider(&project, &session) {
            let account_id =
                super::session_identity::display_account_id(registry, p, &session, home);
            value["session"] = json!({"provider":p,"accountId":account_id,"override":session.pointer("/runtimeSettings/accountPolicyOverride"),"policy":launch::effective_policy(registry,p,&session),"recovery":super::api_errors::shown_recovery(&session),"accountSwitch":session.pointer("/runtimeSettings/accountSwitch")});
            if launch::session_uses_own_login(p, &session) {
                value["session"]["usesOwnLogin"] = json!(true);
            }
        }
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A new account shows its usage in the sidebar and may be switched to automatically.
    #[test]
    fn a_new_account_starts_shown_in_the_sidebar_and_eligible() {
        let found = DiscoveredAccount {
            provider: Provider::Claude,
            selector: "3".into(),
            identity: "someone@example.com".into(),
            name: "Work".into(),
            email: "someone@example.com".into(),
            status: "ready".into(),
            shared_history: true,
            usage: vec![],
            reset_credits: None,
            reset_credit_details: None,
            reset_credits_error: None,
            usage_updated_at: None,
            usage_error: None,
            usage_stale: false,
            plan: None,
        };
        let saved = new_saved_account(&found);
        assert_eq!(saved.id, account_id(&found));
        assert_eq!(
            (saved.selector.as_str(), saved.name.as_str()),
            ("3", "Work")
        );
        assert!(saved.show_in_titlebar && saved.eligible && saved.shared_history);
        assert!(!saved.user_disabled && saved.disabled.is_none());
    }

    /// An account saved before this default existed keeps the sidebar choice it has.
    #[test]
    fn a_saved_account_keeps_its_sidebar_choice() {
        let hidden: SavedAccount = serde_json::from_value(json!({
            "id": "claude-1", "provider": "claude", "selector": "1", "identity": "a",
            "name": "A", "color": "neutral", "showInTitlebar": false,
            "eligible": true, "sharedHistory": true
        }))
        .unwrap();
        assert!(!hidden.show_in_titlebar);
    }
}
