//! Who names the account in a request: the person, or an agent. An agent's follows the rules of
//! `agents switch-account` and `start-thread --account` (cli.rs, launch.rs) on every route: an
//! account Ghostex may switch to by itself, and one the chat's Space uses. The route says who asked
//! (route_http/dispatch.rs), and for a create from a connected computer that computer's relay does.
//! A call Ghostex makes itself carries no mark.

use axum::http::HeaderMap;
use rusqlite::Connection;
use serde_json::{json, Map, Value};

use super::model::{Provider, Registry, Snapshot};
use crate::domain::DomainStateError;
use crate::security::Principal;

/// Set on a request an agent sent.
pub(crate) const BY_AGENT: &str = "accountNamedByAgent";
/// Set by a connected computer's relay on a create the person there asked for.
pub(crate) const RELAYED_HEADER: &str = "x-ghostex-relayed-account-pick";

/// Which account or hub a chat is on, who picked it and what moves it, and the record of a Claude
/// cloud session, which holds its account: written by gxserver, so an agent's update keeps them as
/// stored.
const ACCOUNT_KEYS: [&str; 8] = [
    "accountId",
    "accountCommand",
    "accountBaseCommand",
    "accountSwitch",
    super::queued_switch::KEY,
    super::space_pool::PICK_KEY,
    super::hub::launch::RUNTIME_KEY,
    crate::claude_cloud::RECORD_KEY,
];

pub(crate) fn makes_chats(path: &str) -> bool {
    crate::coordinators::SESSION_CREATE_ENDPOINTS.contains(&path)
}

/// Writes who asked on a request that can name an account, over anything it says itself.
pub(crate) fn mark(caller: &Principal, path: &str, headers: &HeaderMap, body: &mut Value) {
    let names_one = makes_chats(path)
        || matches!(
            path,
            "/api/updateSession"
                | "/api/agentAccounts"
                | "/api/claudeCloud"
                | "/api/startCloudWork"
        );
    let params = body.get_mut("params").and_then(Value::as_object_mut);
    let Some(params) = params.filter(|_| names_one) else {
        return;
    };
    let relayed = matches!(caller, Principal::Peer { .. })
        && headers
            .get(RELAYED_HEADER)
            .is_some_and(|value| value.as_bytes() == b"1");
    write(params, path, caller.is_users_own_caller() || relayed);
}

fn write(params: &mut Map<String, Value>, path: &str, is_person: bool) {
    params.remove(BY_AGENT);
    if is_person {
        return;
    }
    params.insert(BY_AGENT.to_string(), json!(true));
    if !makes_chats(path) {
        return;
    }
    if let Some(runtime) = params
        .get_mut("runtimeSettings")
        .and_then(Value::as_object_mut)
    {
        // `createSession` stores its settings as they come; the others read the account
        // ([`take_named`]).
        let reads_account = path != "/api/createSession";
        for key in ACCOUNT_KEYS {
            if !(reads_account && key == "accountId") {
                runtime.remove(key);
            }
        }
    }
}

/// [`mark`] for a call a route makes of a request it reads itself (session_chat_send/answer_http.rs):
/// `caller` is `None` for Ghostex's own, and `is_vouched` when the person's click was checked already.
pub(crate) fn mark_call(
    caller: Option<&Principal>,
    is_vouched: bool,
    params: &mut Map<String, Value>,
) {
    let is_person = is_vouched || caller.is_none_or(Principal::is_users_own_caller);
    params.remove(BY_AGENT);
    if !is_person {
        params.insert(BY_AGENT.to_string(), json!(true));
    }
}

/// Whether a create names its account, which is then checked against a current usage reading.
pub(crate) fn names_account(params: &Map<String, Value>) -> bool {
    params.contains_key("account")
        || is_agent(params)
            && params
                .get("runtimeSettings")
                .is_some_and(|runtime| runtime["accountId"].is_string())
}

pub(crate) fn is_agent(params: &Map<String, Value>) -> bool {
    params.get(BY_AGENT) == Some(&json!(true))
}

/// Takes the account an agent put in a new chat's `runtime`, to be read as `--account`. A hub is
/// left to the rule for new sessions.
pub(crate) fn take_named(
    params: &Map<String, Value>,
    runtime: &mut Map<String, Value>,
) -> Option<String> {
    if !is_agent(params) {
        return None;
    }
    let id = runtime.remove("accountId")?;
    let id = id.as_str()?.trim();
    (!id.is_empty() && !id.starts_with(super::hub::launch::ACCOUNT_PREFIX)).then(|| id.to_string())
}

/// The account named for a chat about to be made: `agent` is its id, icon and command. Refused when
/// it is manual only or its Space doesn't use it, unless `user_named`.
pub(crate) fn for_new_chat(
    db: &Connection,
    project: &Value,
    runtime: &Map<String, Value>,
    params: &Map<String, Value>,
    agent: (&str, Option<&str>, Option<&str>),
    wanted: &str,
    user_named: bool,
) -> Result<String, DomainStateError> {
    let (agent_id, icon, command) = agent;
    let id = super::launch::requested_account(db, agent_id, icon, command, wanted, user_named)?;
    if !user_named {
        super::space_pool::refuse_outside(db, project, runtime, params, &id)?;
    }
    Ok(id)
}

/// Refuses to move `session` to the account `id` for an agent, as [`for_new_chat`] refuses one.
pub(super) fn refuse_move(
    db: &Connection,
    registry: &Registry,
    snapshot: &Snapshot,
    project: &Value,
    session: &Value,
    id: &str,
) -> Result<(), DomainStateError> {
    let is_cloud = session["runtimeSettings"]["claudeCloud"].is_object();
    let provider = match is_cloud {
        true => Some(Provider::Claude),
        false => super::launch::account_provider(project, session),
    };
    let Some(provider) = provider else {
        return Ok(());
    };
    let (account, _) = super::cli::resolve_ready_account(registry, snapshot, provider, id, false)?;
    super::space_pool::refuse_move_outside(db, registry, session, provider, &account.id)
}

/// Puts what an agent's update of `session` says about its account back as stored.
pub(crate) fn keep_stored(session: Option<&Value>, params: &mut Map<String, Value>) {
    if !is_agent(params) {
        return;
    }
    params.remove(BY_AGENT);
    let Some(runtime) = params
        .get_mut("runtimeSettings")
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    let stored = session.map(|session| &session["runtimeSettings"]);
    for key in ACCOUNT_KEYS {
        match stored.and_then(|stored| stored.get(key)) {
            Some(value) => runtime.insert(key.to_string(), value.clone()),
            None => runtime.remove(key),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked() -> Map<String, Value> {
        let params = json!({
            BY_AGENT: false,
            "runtimeSettings": {
                "accountId": "a",
                "accountPick": { "id": "a" },
                "accountSwitch": { "toAccountId": "a" },
                "other": 1,
            },
        });
        params.as_object().cloned().expect("an object")
    }

    #[test]
    fn the_route_says_who_asked() {
        let mut agent = asked();
        write(&mut agent, "/api/createAgentSession", false);
        assert!(is_agent(&agent));
        assert_eq!(
            agent["runtimeSettings"],
            json!({ "accountId": "a", "other": 1 })
        );
        let mut plain = asked();
        write(&mut plain, "/api/createSession", false);
        assert_eq!(plain["runtimeSettings"], json!({ "other": 1 }));
        let mut person = asked();
        person.insert(BY_AGENT.to_string(), json!(true));
        write(&mut person, "/api/createAgentSession", true);
        assert!(!is_agent(&person));
        assert_eq!(person["runtimeSettings"], asked()["runtimeSettings"]);
    }

    #[test]
    fn a_routes_own_call_says_who_asked() {
        let by = |caller: Option<&Principal>, is_vouched| {
            let mut params = asked();
            mark_call(caller, is_vouched, &mut params);
            is_agent(&params)
        };
        let person = Principal::Owner {
            device_id: "d".to_string(),
        };
        let other = Principal::Peer {
            server_id: "S2".to_string(),
            name: "Other".to_string(),
            user_acted: None,
        };
        assert!(by(Some(&other), false) && by(Some(&Principal::Anonymous), false));
        assert!(!by(Some(&other), true) && !by(Some(&person), false) && !by(None, false));
    }

    #[test]
    fn an_agents_account_is_read_as_a_named_one() {
        let mut params = asked();
        let mut runtime = params["runtimeSettings"]
            .as_object()
            .cloned()
            .expect("an object");
        assert_eq!(take_named(&params, &mut runtime), None);
        assert_eq!(runtime["accountId"], "a");
        params.insert(BY_AGENT.to_string(), json!(true));
        assert_eq!(take_named(&params, &mut runtime).as_deref(), Some("a"));
        assert!(!runtime.contains_key("accountId"));
        runtime.insert("accountId".to_string(), json!("cliproxy:one"));
        assert_eq!(take_named(&params, &mut runtime), None);
        assert!(!runtime.contains_key("accountId"));
    }

    #[test]
    fn an_agent_writes_no_cloud_record_and_no_hub() {
        let sent = || {
            let runtime = json!({
                "claudeCloud": { "state": "draft", "accountId": "a" },
                "cliproxyHubId": "one",
                "other": 1,
            });
            let params = json!({ "runtimeSettings": runtime });
            params.as_object().cloned().expect("an object")
        };
        for path in crate::coordinators::SESSION_CREATE_ENDPOINTS {
            let mut create = sent();
            write(&mut create, path, false);
            assert_eq!(create["runtimeSettings"], json!({ "other": 1 }), "{path}");
        }
        let record = json!({ "state": "draft", "accountId": "b" });
        let session = json!({ "runtimeSettings": { "claudeCloud": record } });
        let mut update = sent();
        write(&mut update, "/api/updateSession", false);
        keep_stored(Some(&session), &mut update);
        assert_eq!(
            update["runtimeSettings"],
            json!({ "claudeCloud": record, "other": 1 })
        );
    }

    #[test]
    fn an_agents_update_keeps_the_stored_account() {
        let session = json!({ "runtimeSettings": { "accountId": "b", "accountCommand": "x" } });
        let mut agent = asked();
        write(&mut agent, "/api/updateSession", false);
        keep_stored(Some(&session), &mut agent);
        assert_eq!(
            Value::Object(agent),
            json!({ "runtimeSettings": { "accountId": "b", "accountCommand": "x", "other": 1 } })
        );
        let mut person = asked();
        write(&mut person, "/api/updateSession", true);
        keep_stored(Some(&session), &mut person);
        assert_eq!(person["runtimeSettings"], asked()["runtimeSettings"]);
    }
}
