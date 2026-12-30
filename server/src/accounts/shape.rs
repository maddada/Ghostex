//! `/api/readAccountShape`: what decides how many rows Settings > Accounts has. The desktop asks it by
//! itself, before the page was ever opened (settings_modal/first_shapes.rs). The page's own read can
//! start Claude Swap and Codex Swap, read usage at every service and ask the user's other computers;
//! this one counts what is saved and what gxserver has read already. Its answer has the form of
//! `list`, so the page counts both the same way, but says nothing of whose accounts they are.
//! Settings > Workspaces asks it too (`forWorkspaces`), for the accounts alone.
use super::{
    claude_connectors::read_account_claude_ai_connectors, endpoint::account_id, hub, long_token,
    model::*, store, usage_only,
};
use crate::domain::DomainStateError;
use crate::server::AppState;
use serde_json::{json, Map, Value};
use std::path::Path;
use std::time::{Duration, Instant};

pub(crate) const ENDPOINT: &str = "/api/readAccountShape";

/// The app asks right after its start, while its sidebar still waits for the first reading.
const LONGEST: Duration = Duration::from_secs(25);
const LOOK_EVERY: Duration = Duration::from_secs(1);

/// The shape, once the accounts were read by whoever needs them. It never has them read itself.
pub(crate) async fn read(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let started = Instant::now();
    let for_workspaces = params.get("forWorkspaces").and_then(Value::as_bool) == Some(true);
    loop {
        let blocking = state.clone();
        let shape = tokio::task::spawn_blocking(move || match for_workspaces {
            true => known_for_workspaces(&blocking),
            false => known(&blocking),
        })
        .await;
        let shape = shape.map_err(|_| {
            DomainStateError::corrupt_state("Counting the accounts stopped unexpectedly.")
        })?;
        if let Some(shape) = shape? {
            return Ok(shape);
        }
        if started.elapsed() >= LONGEST {
            return Err(DomainStateError::bad_request(
                "The accounts weren't read yet.",
            ));
        }
        tokio::time::sleep(LOOK_EVERY).await;
    }
}

/// `None` while a part wasn't read since gxserver's start.
fn known(state: &AppState) -> Result<Option<Value>, DomainStateError> {
    if !crate::agent_data_access::sign_ins_allowed() {
        let why = crate::agent_data_access::SIGN_INS_NOT_ALLOWED;
        return Err(DomainStateError::bad_request(why));
    }
    let snapshot = state.accounts.snapshot();
    if snapshot.fetched_at.is_none() {
        return Ok(None);
    }
    let hubs = if hub::enabled(&state.paths) {
        let Some(hubs) = hub::account_counts(&state.paths) else {
            return Ok(None);
        };
        Some(hubs)
    } else {
        None
    };
    let db = crate::storage::open_gxserver_database(&state.paths).map_err(store::error)?;
    let mut shape = json!({
        "accounts": states(&store::read(&db)?, &snapshot),
        "usageAccounts": usage_only::states(&state.paths),
        "yearCard": long_token::card_facts(&state.paths, &db)?,
    });
    if let Some(hubs) = hubs {
        let hubs = hubs.into_iter();
        let hubs = hubs.map(|accounts| json!({ "accounts": vec![json!({}); accounts] }));
        shape["cliproxyHubs"] = hubs.collect();
    }
    Ok(Some(shape))
}

/// The saved accounts with what a workspace's card counts beside their number: which of them it
/// picked, so their ids, and whether a Claude account's claude.ai connectors were ever seen.
fn known_for_workspaces(state: &AppState) -> Result<Option<Value>, DomainStateError> {
    // As in `list`: with Don't allow no account shows on that page.
    if !crate::agent_data_access::sign_ins_allowed() {
        return Ok(Some(json!({ "accounts": [] })));
    }
    let snapshot = state.accounts.snapshot();
    if snapshot.fetched_at.is_none() {
        return Ok(None);
    }
    let db = crate::storage::open_gxserver_database(&state.paths).map_err(store::error)?;
    let registry = store::read(&db)?;
    let accounts = states_for_workspaces(&registry, &snapshot, &state.paths.home_dir);
    Ok(Some(json!({ "accounts": accounts })))
}

fn states_for_workspaces(registry: &Registry, snapshot: &Snapshot, home: &Path) -> Vec<Value> {
    let mut states = states(registry, snapshot);
    for (state, saved) in states.iter_mut().zip(&registry.accounts) {
        state["id"] = json!(saved.id);
        if saved.provider != Provider::Claude {
            continue;
        }
        let mut found = snapshot.accounts.iter();
        let (selector, identity) = match found.find(|found| account_id(found) == saved.id) {
            Some(found) => (&found.selector, &found.identity),
            None => (&saved.selector, &saved.identity),
        };
        let seen = read_account_claude_ai_connectors(home, selector, identity).detected;
        state["claudeAiConnectors"] = json!({ "detected": seen });
    }
    states
}

/// The saved accounts, each with the status `state_value` (endpoint_state.rs) gives it.
fn states(registry: &Registry, snapshot: &Snapshot) -> Vec<Value> {
    let state = |saved: &SavedAccount| {
        let mut found = snapshot.accounts.iter();
        let status = match found.find(|found| account_id(found) == saved.id) {
            _ if saved.user_disabled => "disabled",
            Some(found) => found.status.as_str(),
            None => "unavailable",
        };
        json!({
            "provider": saved.provider,
            "registered": true,
            "status": status,
            "userDisabled": saved.user_disabled,
            "signInIgnored": saved.sign_in_ignored,
        })
    };
    registry.accounts.iter().map(state).collect()
}

#[cfg(test)]
mod tests {
    use super::super::endpoint::new_saved_account;
    use super::*;

    fn found(provider: Provider, name: &str, status: &str) -> DiscoveredAccount {
        DiscoveredAccount {
            provider,
            selector: "1".into(),
            identity: format!("{name}-identity"),
            name: name.into(),
            email: format!("{name}@example.com"),
            status: status.into(),
            shared_history: true,
            usage: Vec::new(),
            reset_credits: None,
            reset_credit_details: None,
            reset_credits_error: None,
            usage_updated_at: None,
            usage_error: None,
            usage_stale: false,
            plan: None,
            login_ends_at: None,
            long_token: false,
        }
    }

    #[test]
    fn the_states_of_the_saved_accounts_name_nobody() {
        let mut accounts = vec![
            found(Provider::Claude, "mara", "ready"),
            found(Provider::Claude, "team", "token_expired"),
            found(Provider::Codex, "paused", "ready"),
            found(Provider::Codex, "gone", "ready"),
            found(Provider::Codex, "unsaved", "ready"),
        ];
        accounts[0].identity = "mara@example.com:org-identity".into();
        let mut registry = Registry::default();
        registry.accounts = accounts[..4].iter().map(new_saved_account).collect();
        registry.accounts[1].sign_in_ignored = true;
        registry.accounts[2].user_disabled = true;
        let snapshot = Snapshot {
            accounts: accounts
                .into_iter()
                .filter(|account| account.name != "gone")
                .collect(),
            ..Snapshot::default()
        };

        let states = states(&registry, &snapshot);
        let status = |at: usize| states[at]["status"].as_str().unwrap();
        assert_eq!(states.len(), 4);
        assert_eq!((status(0), status(1)), ("ready", "token_expired"));
        assert_eq!((status(2), status(3)), ("disabled", "unavailable"));
        assert_eq!(states[1]["signInIgnored"], true);
        let sent = json!(states).to_string();
        for private in ["mara", "team", "example.com", "identity"] {
            assert!(!sent.contains(private), "{private} is sent");
        }
        assert!(!sent.contains(&registry.accounts[0].id));

        // Workspaces gets the ids it has picks of, and nothing else that names somebody.
        let home = tempfile::tempdir().unwrap();
        let profile = json!({
            "oauthAccount": {
                "emailAddress": "mara@example.com",
                "organizationUuid": "org-identity",
            },
            "claudeAiMcpEverConnected": ["claude.ai Slack"],
        });
        std::fs::write(home.path().join(".claude.json"), profile.to_string()).unwrap();
        let states = states_for_workspaces(&registry, &snapshot, home.path());
        let ids = registry.accounts.iter().map(|saved| json!(saved.id));
        assert!(states.iter().map(|state| state["id"].clone()).eq(ids));
        let seen = |at: usize| states[at]["claudeAiConnectors"]["detected"].as_bool();
        assert_eq!((seen(0), seen(1), seen(2)), (Some(true), Some(false), None));
        let sent = json!(states).to_string();
        for private in ["mara", "team", "example.com", "-identity"] {
            assert!(!sent.contains(private), "{private} is sent to Workspaces");
        }
    }
}
