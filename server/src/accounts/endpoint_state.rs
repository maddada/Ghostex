//! The accounts response shared by Settings, chat, the sidebar and the CLI.
use super::{
    endpoint::{account_id, get_session, required},
    helpers, launch,
    model::*,
    store,
};
use crate::domain::{DomainRepository, DomainStateError};
use serde_json::{json, Map, Value};
use std::collections::HashMap;

const SAVED_LOGIN_MISSING: &str = "This account isn't signed in on this computer. Reconnect it.";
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
pub(super) fn state_value(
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
        let mut row = json!({"id":id,"provider":found.provider,"selector":found.selector,"name":saved.map(|a|a.name.as_str()).unwrap_or(&found.name),"email":found.email,"indicator":saved.map(|a|a.indicator.as_str()).unwrap_or(""),"color":saved.map(|a|a.color.as_str()).unwrap_or("neutral"),"eligible":saved.is_some_and(|a|a.eligible),"rigid":saved.is_some_and(|a|a.rigid),"registered":saved.is_some(),"showInTitlebar":saved.is_some_and(|a|a.show_in_titlebar&&!a.user_disabled),"userDisabled":saved.is_some_and(|a|a.user_disabled),"signInIgnored":saved.is_some_and(|a|a.sign_in_ignored),"sharedHistory":saved.is_some_and(|a|a.shared_history)||found.shared_history,"disabledReason":saved.and_then(|a|a.disabled.as_ref()).map(|d|d.reason.as_str()),"status":found.status,"usage":found.usage,"resetCredits":found.reset_credits,"resetCreditDetails":found.reset_credit_details,"resetCreditsError":found.reset_credits_error,"usageUpdatedAt":found.usage_updated_at,"usageError":found.usage_error,"usageStale":found.usage_stale,"sessionCount":session_counts.get(&id).copied().unwrap_or(0)});
        row["signInEndsAt"] = json!(found.login_ends_at);
        row["signInEndsSoon"] = json!(
            super::sign_in_ends::soon(found.login_ends_at.as_deref(), chrono::Utc::now())
                && !super::long_token::needs_no_sign_in(&id)
        );
        row["longToken"] = super::long_token::row_value(&id, found.long_token);
        row["oneYear"] = super::long_token::one_year_value(&id);
        row["usageFrom"] = super::long_token::usage::from_value(found, &id);
        // The registry wins over a reading cached or started before Pause. Retain
        // identity and the saved sidebar preference, never its stale meters or warnings.
        if saved.is_some_and(|account| account.user_disabled) {
            row["status"] = json!("disabled");
            row["usage"] = json!([]);
            for key in [
                "usageError",
                "usageUpdatedAt",
                "resetCredits",
                "resetCreditDetails",
                "resetCreditsError",
                "signInEndsAt",
            ] {
                row[key] = Value::Null;
            }
            row["usageStale"] = json!(false);
            row["signInEndsSoon"] = json!(false);
        }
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
            let mut row = json!({"id":saved.id,"provider":saved.provider,"selector":saved.selector,"name":saved.name,"email":"","indicator":saved.indicator,"color":saved.color,"eligible":saved.eligible,"rigid":saved.rigid,"registered":true,"showInTitlebar":saved.show_in_titlebar&&!saved.user_disabled,"userDisabled":saved.user_disabled,"signInIgnored":saved.sign_in_ignored,"sharedHistory":saved.shared_history,"status":if saved.user_disabled {"disabled"} else if loading {"loading"} else {"unavailable"},"usage":[],"usageError":if loading || saved.user_disabled {None} else {Some(SAVED_LOGIN_MISSING)},"sessionCount":session_counts.get(&saved.id).copied().unwrap_or(0)});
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
    for row in &mut rows {
        let id = row["id"].as_str();
        let saved = registry.accounts.iter().find(|a| Some(a.id.as_str()) == id);
        row["keepApart"] = json!(saved.is_some_and(|a| a.keep_apart));
    }
    // Pausing a saved login must not bring its duplicate hub meter back.
    // A signed-out (but enabled) login still yields to its working hub twin.
    let swap_logins: Vec<Value> = rows
        .iter()
        .filter(|row| {
            row["registered"] == true && (row["userDisabled"] == true || row["status"] == "ready")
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
    let helper_rows:Vec<_>=[Provider::Claude,Provider::Codex].into_iter().map(|p|json!({"provider":p,"installed":helpers::executable(home,p.helper()).is_some(),"cliInstalled":helpers::executable(home,p.id()).is_some(),"error":snapshot.errors.get(&p),"installCommand":p.install_command(home),"installRunInTerminal":match p{Provider::Claude=>crate::shown_commands::CLAUDE_SWAP_INSTALL,Provider::Codex=>crate::shown_commands::CODEX_SWAP_INSTALL,Provider::Grok=>""},"loginCommand":p.login_command(),"codexSwapNeedsUpdate":p==Provider::Codex&&super::helper_tools::codex_swap_needs_update_to_add(home)})).collect();
    let mut value = json!({"accounts":rows,"helpers":helper_rows,"defaults":{"claude":registry.defaults.get(&Provider::Claude).cloned().unwrap_or_default(),"codex":registry.defaults.get(&Provider::Codex).cloned().unwrap_or_default(),"grok":registry.defaults.get(&Provider::Grok).cloned().unwrap_or_default()},"defaultAccounts":super::default_account::quick_launch_accounts(registry,snapshot),"newSessionAccounts":registry.new_session_accounts});
    value["swapLogins"] = json!(swap_logins);
    if !titlebar && operation != Some("session") {
        super::membership::describe(repository.db, &mut value)?;
    }
    super::grok_limit::describe(registry, &mut value);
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
            // The lane a new chat of Ghostex Flow would be made in, when the client names it.
            let mut runtime = Map::new();
            if let Some(lane) = params.get(crate::flow_lanes::MADE_IN_KEY) {
                runtime.insert(crate::flow_lanes::MADE_IN_KEY.into(), lane.clone());
            }
            for provider in Provider::ALL {
                let Some(pool) = super::workspace_pool::new_session_pool(
                    repository.db,
                    &project,
                    &runtime,
                    params,
                    provider,
                )?
                else {
                    continue;
                };
                // The pool itself, so `coordinator start-thread` picks a thread's account only
                // from it (ghostex_cli/coordinator/thread_account.rs).
                value["workspaceAccounts"][provider.id()] = json!(*pool);
                let model = super::default_account::launch_model(provider, None);
                let account = super::default_account::quick_launch_account_from_pool(
                    registry, snapshot, provider, &model, &pool,
                )
                .map(|account| account.id.clone());
                if account.is_some() || pool.space.is_some() {
                    value["defaultAccounts"][provider.id()] = json!(account);
                }
                if let Some(space) = &pool.space {
                    value["accountsSpace"][provider.id()] = json!(space.name);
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
        } else if let Some(p) = launch::account_provider(&project, &session) {
            let account_id =
                super::session_identity::display_account_id(registry, p, &session, home);
            let removed = super::removed_account::of_session(registry, &project, &session);
            value["session"] = json!({"provider":p,"accountId":account_id,"override":session.pointer("/runtimeSettings/accountPolicyOverride"),"policy":launch::effective_policy(registry,p,&session),"recovery":super::api_errors::shown_recovery(&session),"accountSwitch":session.pointer("/runtimeSettings/accountSwitch")});
            // A chat kept apart isn't offered this computer's login, whose chats everyone shares.
            let own_login_refused =
                super::apart::move_refusal(repository.db, registry, &session, None)?.is_some();
            if let Some(removed) = removed.filter(|_| !own_login_refused) {
                value["session"]["accountRemoved"] = json!(true);
                if !removed.label.is_empty() {
                    value["session"]["removedAccountName"] = json!(removed.label);
                }
            }
            // Why the menu can't offer an account to this chat (apart.rs), null for the others.
            for row in value["accounts"].as_array_mut().into_iter().flatten() {
                let id = row["id"].as_str().map(str::to_string);
                if id.is_some() && row["provider"] == json!(p) {
                    row["switchRefusal"] = json!(super::apart::move_refusal(
                        repository.db,
                        registry,
                        &session,
                        id.as_deref(),
                    )?);
                }
            }
            // A quiet chat may have no transcript update for a while. Include its committed
            // wait in the pick/cancel reply so the controls change as soon as it succeeds.
            if matches!(
                params.get("operation").and_then(Value::as_str),
                Some("select" | "cancelQueuedSwitch")
            ) {
                value["session"]["accountSwitchQueued"] = if sign_ins_allowed {
                    session["runtimeSettings"][super::queued_switch::KEY].clone()
                } else {
                    Value::Null
                };
            }
            if launch::session_uses_own_login(p, &session) {
                value["session"]["usesOwnLogin"] = json!(true);
            }
        }
    }
    Ok(value)
}
