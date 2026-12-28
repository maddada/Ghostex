//! Settings > Connectors' calls for Slack in Claude: the workspace's Claude accounts and whether
//! each is signed in, signing one in or out. This computer only: the sign-ins live with its Claude
//! accounts, so the main computer for connectors has no part in them.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use crate::accounts::model::{Provider, SavedAccount};
use crate::domain::DomainStateError;
use crate::server::AppState;

use super::super::api::{failed, workspace_param};
use super::super::claude_logins::claude_account;
use super::super::events::broadcast_connectors_changed;
use super::super::workspace::connector_workspaces;
use super::{sign_in, store};

/// Claude takes a few seconds to add Slack and print its page, longer on a busy computer.
const PAGE_WAIT: Duration = Duration::from_secs(40);

/// The Claude accounts of `workspace`: the ones it picked, or all while it picked none.
fn accounts(state: &AppState, workspace: &str) -> Result<Vec<SavedAccount>, DomainStateError> {
    let db = crate::storage::open_gxserver_database(&state.paths)
        .map_err(|error| DomainStateError::corrupt_state(error.to_string()))?;
    let picked = if crate::workspaces::workspaces_feature_enabled() {
        crate::workspaces::workspace_claude_account_ids(
            &crate::workspaces::read_sidebar_workspaces(&db)?,
            workspace,
        )
    } else {
        Vec::new()
    };
    Ok(crate::accounts::store::read(&db)?
        .accounts
        .into_iter()
        .filter(|account| account.provider == Provider::Claude && !account.user_disabled)
        .filter(|account| !account.selector.trim().is_empty())
        .filter(|account| picked.is_empty() || picked.contains(&account.id))
        .collect())
}

/// `claudeSlack` in `/api/readConnectors`: each account as `none`, `waiting` or `signedIn`.
pub(crate) fn claude_slack_status(state: &AppState, workspace: &str) -> Value {
    let running = sign_in::running();
    let accounts = accounts(state, workspace).unwrap_or_default();
    json!({
        "accounts": accounts.iter().map(|account| {
            let waiting = running.as_ref().filter(|run| run.is(workspace, &account.id));
            json!({
                "accountId": account.id,
                "label": account.display_name(),
                "email": account.identity.split(':').next().unwrap_or_default(),
                "state": if waiting.is_some() {
                    "waiting"
                } else if store::signed_in(&state.paths, workspace, &account.identity) {
                    "signedIn"
                } else {
                    "none"
                },
                "signInUrl": waiting.and_then(page),
                "error": sign_in::failure(workspace, &account.id),
            })
        }).collect::<Vec<_>>(),
    })
}

fn page(run: &sign_in::Run) -> Option<String> {
    run.url
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clone()
}

struct Target {
    workspace: String,
    server: String,
    account: SavedAccount,
    argv: Vec<String>,
    folder: PathBuf,
}

fn target(state: &AppState, params: &Map<String, Value>) -> Result<Target, DomainStateError> {
    let workspace = workspace_param(state, params)?;
    let account = claude_account(state, params)?;
    let home = crate::accounts::launch::home()?;
    let argv = crate::accounts::launch::claude_argv(&home, &account)?;
    let folder = store::sign_in_folder(&state.paths, &workspace)
        .map_err(|error| failed(format!("Couldn't make a folder for Slack: {error}")))?;
    let workspace_name = connector_workspaces(&state.paths)?
        .into_iter()
        .find(|known| known.id == workspace)
        .map(|known| known.name)
        .unwrap_or_default();
    let server = store::name_server(&state.paths, &workspace, &workspace_name).map_err(failed)?;
    Ok(Target {
        workspace,
        server,
        account,
        argv,
        folder,
    })
}

/// `/api/signInClaudeSlack` (`workspaceId`, `accountId`): starts the sign-in and answers Slack's
/// page. The outcome comes with `connectorsChanged`. Blocking.
pub(crate) fn sign_in_claude_slack(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let target = target(state, params)?;
    let (paths, hub, server_id) = (
        state.paths.clone(),
        state.event_hub.clone(),
        state.metadata.server_id.clone(),
    );
    let (workspace, identity) = (target.workspace.clone(), target.account.identity.clone());
    let ended = std::sync::Arc::new(std::sync::Mutex::new(None::<String>));
    let own_end = ended.clone();
    let run = sign_in::start(
        target.argv,
        target.folder,
        target.server,
        &target.workspace,
        &target.account.id,
        move |outcome| {
            let outcome =
                outcome.and_then(|()| store::set_signed_in(&paths, &workspace, &identity, true));
            let error = outcome.err();
            *own_end.lock().unwrap_or_else(|error| error.into_inner()) =
                Some(error.clone().unwrap_or_default());
            hub.broadcast(json!({
                "type": super::super::events::CONNECTORS_CHANGED_EVENT_TYPE,
                "protocolVersion": crate::constants::GXSERVER_PROTOCOL_VERSION,
                "serverId": server_id,
                "workspaceId": workspace,
            }));
        },
    );
    let started = Instant::now();
    loop {
        if let Some(url) = page(&run) {
            broadcast_connectors_changed(state, &target.workspace);
            return Ok(json!({
                "workspaceId": target.workspace,
                "accountId": target.account.id,
                "signInUrl": url,
            }));
        }
        let over = ended
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone();
        if let Some(error) = over {
            if error.is_empty() {
                // The account still had this Slack's sign-in.
                return Ok(json!({
                    "workspaceId": target.workspace,
                    "accountId": target.account.id,
                    "alreadySignedIn": true,
                }));
            }
            return Err(failed(error));
        }
        if run.stopped() {
            return Ok(json!({
                "workspaceId": target.workspace,
                "accountId": target.account.id,
                "stopped": true,
            }));
        }
        if started.elapsed() >= PAGE_WAIT {
            run.stop();
            return Err(failed(
                "Claude didn't open Slack's sign-in. Check that this account is signed in under Settings › Accounts, then try again."
                    .to_string(),
            ));
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

/// `/api/finishClaudeSlackSignIn` (`address`): the address Slack sent the browser to on another
/// computer, where nothing answers it.
pub(crate) fn finish_claude_slack_sign_in(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let workspace = workspace_param(state, params)?;
    let address = params
        .get("address")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    if !sign_in::is_return_address(address) {
        return Err(failed(
            "Paste the whole address of the page Slack opened. It starts with http://localhost:3118/callback."
                .to_string(),
        ));
    }
    let account = params
        .get("accountId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let taken = sign_in::running()
        .filter(|run| run.is(&workspace, account))
        .is_some_and(|run| run.paste(address));
    if !taken {
        return Err(failed(
            "That sign-in is over. Press Sign in and start again.".to_string(),
        ));
    }
    Ok(json!({ "workspaceId": workspace, "accountId": account }))
}

/// `/api/cancelClaudeSlackSignIn` (`workspaceId`, `accountId`).
pub(crate) fn cancel_claude_slack_sign_in(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let workspace = workspace_param(state, params)?;
    let account = params
        .get("accountId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    sign_in::cancel(&workspace, account);
    broadcast_connectors_changed(state, &workspace);
    Ok(json!({ "workspaceId": workspace }))
}

/// `/api/signOutClaudeSlack` (`workspaceId`, `accountId`). Blocking.
pub(crate) fn sign_out_claude_slack(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let target = target(state, params)?;
    sign_in::sign_out(&target.argv, &target.folder, &target.server)
        .and_then(|()| {
            store::set_signed_in(
                &state.paths,
                &target.workspace,
                &target.account.identity,
                false,
            )
        })
        .map_err(failed)?;
    broadcast_connectors_changed(state, &target.workspace);
    Ok(json!({ "workspaceId": target.workspace, "accountId": target.account.id }))
}
