//! The workspace an account belongs to, as Settings > Accounts shows and changes it. It is the
//! accounts list of each workspace in Settings > Workspaces (workspaces/store.rs), read from the
//! account's side: an account in no list is Personal, one in several is shown with all of them.

use rusqlite::Connection;
use serde_json::{json, Map, Value};

use super::{apart, model::*, store};
use crate::domain::DomainStateError;
use crate::workspaces::{
    create_workspace_in, read_sidebar_workspaces, update_workspace_in, workspace_account_ids,
    DEFAULT_WORKSPACE_ID,
};

/// This computer's own workspaces, in the user's order. One kept for another computer names that
/// computer's accounts.
fn local(document: &Value) -> Vec<&Value> {
    let ids = document["order"].as_array().into_iter().flatten();
    ids.filter_map(Value::as_str)
        .filter_map(|id| document["workspaces"].get(id))
        .filter(|workspace| workspace["homeMachineId"].as_str().is_none())
        .collect()
}

fn holding(document: &Value, provider: Provider, id: &str) -> Vec<String> {
    local(document)
        .into_iter()
        .filter_map(|workspace| workspace["workspaceId"].as_str())
        .filter(|workspace| {
            workspace_account_ids(document, workspace, provider)
                .iter()
                .any(|held| held == id)
        })
        .map(str::to_string)
        .collect()
}

/// Whether the account is only in workspaces other than Personal.
pub(super) fn outside_personal(document: &Value, provider: Provider, id: &str) -> bool {
    let held = holding(document, provider, id);
    !held.is_empty()
        && !held
            .iter()
            .any(|workspace| workspace == DEFAULT_WORKSPACE_ID)
}

/// Adds each row's `workspaceIds` and the list they name.
pub(super) fn describe(db: &Connection, value: &mut Value) -> Result<(), DomainStateError> {
    let document = read_sidebar_workspaces(db)?;
    for row in value["accounts"].as_array_mut().into_iter().flatten() {
        let provider = serde_json::from_value::<Provider>(row["provider"].clone());
        if let (Ok(provider), Some(id)) = (provider, row["id"].as_str()) {
            row["workspaceIds"] = json!(holding(&document, provider, id));
        }
    }
    value["workspaces"] = local(&document)
        .into_iter()
        .map(|w| json!({"id": w["workspaceId"], "name": w["name"], "kind": w["kind"]}))
        .collect();
    Ok(())
}

/// The workspaces document with the account in `workspace_id` alone.
pub(super) fn placed(
    document: &Value,
    account: &SavedAccount,
    workspace_id: &str,
) -> Result<Value, DomainStateError> {
    let key = match account.provider {
        Provider::Claude => "claudeAccountIds",
        Provider::Codex => "codexAccountIds",
        Provider::Grok => "grokAccountIds",
    };
    let known = |w: &&Value| w["workspaceId"] == workspace_id;
    if !local(document).iter().any(known) {
        return Err(DomainStateError::bad_request("No such workspace."));
    }
    let mut next = document.clone();
    for workspace in local(document) {
        let Some(id) = workspace["workspaceId"].as_str() else {
            continue;
        };
        let mut ids = workspace_account_ids(document, id, account.provider);
        let before = ids.len();
        // An empty list means every account, so Personal's stays empty.
        let joins = id == workspace_id && (id != DEFAULT_WORKSPACE_ID || before > 0);
        if joins && !ids.contains(&account.id) {
            ids.push(account.id.clone());
        } else if id != workspace_id {
            ids.retain(|held| *held != account.id);
        }
        if ids.len() != before {
            let ids = if ids.is_empty() {
                Value::Null
            } else {
                json!(ids)
            };
            next = update_workspace_in(&next, id, &Map::from_iter([(key.to_string(), ids)]))?;
        }
    }
    Ok(next)
}

/// `placed` in a new workspace for work called `name`.
pub(super) fn placed_in_new(
    document: &Value,
    account: &SavedAccount,
    name: &str,
) -> Result<Value, DomainStateError> {
    let params = Map::from_iter([
        ("name".to_string(), json!(name)),
        ("kind".to_string(), json!("work")),
    ]);
    let (id, next) = create_workspace_in(document, &params)?;
    placed(&next, account, &id)
}

/// Personal's accounts always share their chats, so no change may bring one that keeps its chats
/// apart there: not the account's own menu, not a workspace's list, not deleting the workspace.
pub(crate) fn refuse_apart_in_personal(
    db: &Connection,
    before: &Value,
    after: &Value,
) -> Result<(), DomainStateError> {
    if apart::kept(db)?.is_empty() {
        return Ok(());
    }
    let registry = store::read(db)?;
    let comes_back = registry.accounts.iter().find(|a| {
        a.keep_apart
            && outside_personal(before, a.provider, &a.id)
            && !outside_personal(after, a.provider, &a.id)
    });
    match comes_back {
        Some(account) => Err(DomainStateError::bad_request(format!(
            "{} keeps its chats apart, and accounts in Personal share theirs. Turn off Keep its chats apart in Settings > Accounts first.",
            account.display_name()
        ))),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(id: &str) -> SavedAccount {
        serde_json::from_value(json!({
            "id": id, "provider": "claude", "selector": "2", "identity": "a@example.test:",
            "name": "A", "color": "blue", "eligible": true, "sharedHistory": true
        }))
        .unwrap()
    }

    fn held(document: &Value, id: &str) -> Vec<String> {
        holding(document, Provider::Claude, id)
    }

    #[test]
    fn an_account_moves_between_workspaces_and_back_to_personal() {
        let empty = crate::workspaces::normalize_sidebar_workspaces_state(&Value::Null);
        let (a, b) = (account("claude-a"), account("claude-b"));
        assert!(!outside_personal(&empty, Provider::Claude, &a.id));
        let work = placed_in_new(&empty, &a, "Work").unwrap();
        assert!(outside_personal(&work, Provider::Claude, &a.id));
        // Personal still means every account.
        assert!(workspace_account_ids(&work, DEFAULT_WORKSPACE_ID, Provider::Claude).is_empty());
        let id = held(&work, &a.id).remove(0);
        let both = placed(&work, &b, &id).unwrap();
        assert_eq!(held(&both, &b.id), [id.clone()]);
        let back = placed(&both, &a, DEFAULT_WORKSPACE_ID).unwrap();
        assert!(held(&back, &a.id).is_empty() && held(&back, &b.id) == [id]);
        assert!(placed(&back, &a, "ws-gone").is_err());
    }

    #[test]
    fn personals_own_list_gains_and_loses_the_account() {
        let empty = crate::workspaces::normalize_sidebar_workspaces_state(&Value::Null);
        let (a, b) = (account("claude-a"), account("claude-b"));
        let list = json!({"claudeAccountIds": ["claude-a", "claude-b"]});
        let list = list.as_object().unwrap();
        let picked = update_workspace_in(&empty, DEFAULT_WORKSPACE_ID, list).unwrap();
        let work = placed_in_new(&picked, &a, "Work").unwrap();
        assert_eq!(
            workspace_account_ids(&work, DEFAULT_WORKSPACE_ID, Provider::Claude),
            [b.id.clone()]
        );
        let back = placed(&work, &a, DEFAULT_WORKSPACE_ID).unwrap();
        assert_eq!(held(&back, &a.id), [DEFAULT_WORKSPACE_ID]);
        assert!(!outside_personal(&back, Provider::Claude, &a.id));
    }
}
