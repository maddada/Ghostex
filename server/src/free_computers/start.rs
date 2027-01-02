//! The check every agent's start passes, on the computer the work would run on: the user's rule
//! for it, whether they are using it, and the memory and storage that stay free.

use std::sync::Arc;

use serde_json::Value;

use super::presence::now_ms;
use super::rules::{refusal, Claim, ComputerRules, Rule, Seen};
use crate::security::Principal;
use crate::server::AppState;

/// What a start says about itself: `{ light, releaseInstall }`. A client from before this has
/// none.
pub const START_CHECK_PARAM: &str = "startCheck";

/// Its member with the rule the coordinator that starts the thread has for the computer instead of
/// the one in Settings, as its Control panel says.
const OWN_RULE: &str = "ownRule";

/// The error code of a refused start.
pub(crate) const NOT_FREE_CODE: &str = "computerNotFree";

/// Writes which computer's agent asks for a new session, and drops the mark from anyone else, so
/// a caller can't pass its work off as the user's own.
pub(crate) fn mark_started_from(caller: &Principal, path: &str, body: &mut Value) {
    let Some(params) = body.get_mut("params").and_then(Value::as_object_mut) else {
        return;
    };
    let key = super::STARTED_FROM_COMPUTER_KEY;
    params.remove(key);
    // A coordinator's own rule for this computer comes only with a call another computer's
    // gxserver passed on (`prepare_relay`).
    if !matches!(caller, Principal::Peer { .. }) {
        if let Some(check) = params
            .get_mut(START_CHECK_PARAM)
            .and_then(Value::as_object_mut)
        {
            check.remove(OWN_RULE);
        }
    }
    if let Some(settings) = params
        .get_mut("runtimeSettings")
        .and_then(Value::as_object_mut)
    {
        settings.remove(key);
    }
    let Principal::Peer { server_id, .. } = caller else {
        return;
    };
    // The worktree create takes its settings as params of their own (worktree_ops/sessions.rs).
    if path == "/api/createWorktreeSession" {
        params.insert(key.to_string(), Value::String(server_id.clone()));
        return;
    }
    if let Some(settings) = params
        .entry("runtimeSettings")
        .or_insert_with(|| Value::Object(Default::default()))
        .as_object_mut()
    {
        settings.insert(key.to_string(), Value::String(server_id.clone()));
    }
}

pub(crate) fn claim(params: &Value) -> Claim {
    let flag = |key: &str| {
        params
            .pointer(&format!("/{START_CHECK_PARAM}/{key}"))
            .and_then(Value::as_bool)
            == Some(true)
    };
    Claim {
        light: flag("light"),
        release_install: flag("releaseInstall"),
    }
}

/// This computer as a start sees it.
pub(super) fn own_seen() -> Seen {
    match super::own_now() {
        Some(own) if now_ms() - own.read_at < super::peers::OLD_AFTER_MS => Seen::Reading {
            state: own.using,
            since: own.since,
            memory_free: Some(own.readings.memory_free),
            storage_free: own.readings.storage_free,
        },
        _ => Seen::Silent,
    }
}

/// Why the create `body` asks for may not start here, or `None`.
///
/// Only agents are checked: another computer's (`Peer`), a session's own token, and a
/// coordinator's thread whoever's token carries it. What the user starts in the app, on the phone
/// or in their own terminal always starts, and so does a GBot's chat, whose computer the user
/// picked in its settings.
///
/// CDXC:FreeComputers 2026-12-23 WHY:
/// The computer being started on decides, not only the coordinator's: its reading is seconds old, and an agent that calls it directly (`agents create --computer`) passes the same check. A computer on an older Ghostex sends no `startCheck`, so it can't say a start is light and never saw this rule's words; it is held only to a rule the user chose, so its starts keep working as before.
pub(crate) fn check_create(state: &AppState, caller: &Principal, body: &Value) -> Option<String> {
    let params = body.get("params").unwrap_or(body);
    let host = match caller {
        Principal::Peer { .. } => false,
        Principal::Session { .. } => true,
        _ if params
            .get(crate::agents::codex_lean::COORDINATOR_THREAD_KEY)
            .and_then(Value::as_bool)
            == Some(true) =>
        {
            true
        }
        _ => return None,
    };
    if params.pointer("/runtimeSettings/gbotHome").is_some() {
        return None;
    }
    let own_id = state.metadata.server_id.as_str();
    let name = crate::connected_computers::this_computer_name();
    let coordinator = coordinator_of(state, caller, params);
    let Ok((mut rules, _)) = rules_for(state, coordinator.as_ref(), own_id) else {
        return Some(RULES_UNAVAILABLE.into());
    };
    if matches!(caller, Principal::Peer { .. }) {
        if let Some(rule) = params.pointer(&format!("/{START_CHECK_PARAM}/{OWN_RULE}")) {
            let Some(rule) = rule.as_str().and_then(Rule::from_word) else {
                return Some(RULES_UNAVAILABLE.into());
            };
            // A relay may be older than the sender-side checks. Keep any stricter
            // choice the owner saved on the receiving computer.
            let rule = receiving_rule(rules.chosen(own_id, &name), rule);
            rules.by_id.insert(own_id.to_string(), (name.clone(), rule));
        }
    }
    let said = params.get(START_CHECK_PARAM).is_some();
    if !host && !said && rules.chosen(own_id, &name).is_none() {
        return None;
    }
    // Nothing to ask the computer about: the usual case, a user's own computer.
    if host && rules.rule(own_id, &name, true) == Rule::Always && rules.keep_free(true) == (0, 0) {
        return None;
    }
    refusal(&rules, own_id, &name, host, &own_seen(), claim(params))
}

fn receiving_rule(saved: Option<Rule>, incoming: Rule) -> Rule {
    match (saved, incoming) {
        (Some(Rule::Never), _) | (_, Rule::Never) => Rule::Never,
        (Some(Rule::WhenAway), _) | (_, Rule::WhenAway) => Rule::WhenAway,
        _ => Rule::Always,
    }
}

pub(crate) const RULES_UNAVAILABLE: &str =
    "Not started. Ghostex could not read the rules for this computer. Try again.";

/// Check and forward from the same saved rules. Only a successful lookup can say that
/// a coordinator uses the shared rule.
pub(super) fn rules_for(
    state: &AppState,
    coordinator: Option<&(String, String)>,
    target: &str,
) -> Result<(ComputerRules, Option<Rule>), &'static str> {
    let db = crate::storage::open_gxserver_database(&state.paths).map_err(|_| RULES_UNAVAILABLE)?;
    let mut rules =
        crate::coordinators::saved_computer_rules(&db).map_err(|_| RULES_UNAVAILABLE)?;
    let mut own = None;
    if let Some(key) = coordinator {
        let overrides = crate::coordinators::control::computer_rules(&db, key)
            .map_err(|_| RULES_UNAVAILABLE)?;
        own = overrides.get(target).map(|(_, rule)| *rule);
        rules.by_id.extend(overrides);
    }
    Ok((rules, own))
}

fn coordinator_of(
    state: &AppState,
    caller: &Principal,
    params: &Value,
) -> Option<(String, String)> {
    match caller {
        Principal::Session {
            project_id,
            session_id,
            ..
        } => Some((project_id.clone(), session_id.clone())),
        Principal::Peer { .. } => None,
        // `start-thread` in the user's own terminal names the coordinator it starts it for.
        _ => params
            .get(crate::coordinators::COORDINATOR_THREAD_OF_PARAM)
            .or_else(|| params.get(crate::coordinators::REMOTE_COORDINATOR_THREAD_OF_PARAM))
            .or_else(|| {
                params["runtimeSettings"].get(crate::coordinators::REMOTE_COORDINATOR_THREAD_KEY)
            })
            .and_then(Value::as_str)
            .and_then(|own| crate::coordinators::local_thread_of(own, &state.metadata.server_id)),
    }
}

/// Whether work may start on a computer a coordinator names, checked on the computer the
/// coordinator runs on with what the other one last said (`peers.rs`); that one checks again
/// itself. `rules` are the ones that count for that coordinator.
pub(crate) fn refusal_with(
    state: &AppState,
    rules: &ComputerRules,
    server_id: &str,
    name: &str,
    claim: Claim,
) -> Option<String> {
    let host = server_id == state.metadata.server_id;
    let seen = if host {
        own_seen()
    } else {
        super::peers::last_seen(server_id)
    };
    refusal(rules, server_id, name, host, &seen, claim)
}

/// The relay owns the outgoing rule. Strip a caller's value before any exemption or lookup.
/// Return the sanitized body even when no rule needs to be added.
fn clean_start(body: &[u8]) -> Result<Value, &'static str> {
    let mut body: Value = serde_json::from_slice(body).map_err(|_| RULES_UNAVAILABLE)?;
    let params = start_params(&mut body)?;
    if let Some(check) = params.get_mut(START_CHECK_PARAM) {
        check
            .as_object_mut()
            .ok_or(RULES_UNAVAILABLE)?
            .remove(OWN_RULE);
    }
    Ok(body)
}

fn start_params(body: &mut Value) -> Result<&mut serde_json::Map<String, Value>, &'static str> {
    let body = body.as_object_mut().ok_or(RULES_UNAVAILABLE)?;
    if body.contains_key("params") {
        body.get_mut("params")
            .and_then(Value::as_object_mut)
            .ok_or(RULES_UNAVAILABLE)
    } else {
        Ok(body)
    }
}

/// Check a start before it leaves, including for an older destination with no check of its own.
pub(crate) async fn prepare_relay(
    state: &Arc<AppState>,
    caller: &Principal,
    server_id: &str,
    name: &str,
    endpoint: &str,
    body: &[u8],
) -> Result<Option<Vec<u8>>, String> {
    if !crate::coordinators::SESSION_CREATE_ENDPOINTS.contains(&endpoint) {
        return Ok(None);
    }
    let mut body = clean_start(body)?;
    let params = body.get("params").unwrap_or(&body);
    if !matches!(caller, Principal::Owner { .. } | Principal::Device { .. })
        && params.pointer("/runtimeSettings/gbotHome").is_none()
    {
        let coordinator = coordinator_of(state, caller, params);
        let claim = claim(params);
        super::peers::ask_if_old(state, server_id).await;
        let (state, id, name) = (state.clone(), server_id.to_string(), name.to_string());
        let own = tokio::task::spawn_blocking(move || {
            let (rules, own) = rules_for(&state, coordinator.as_ref(), &id)?;
            if let Some(message) = refusal_with(&state, &rules, &id, &name, claim) {
                return Err(message);
            }
            Ok(own)
        })
        .await
        .map_err(|_| RULES_UNAVAILABLE)??;
        if let Some(rule) = own {
            let check = start_params(&mut body)?
                .entry(START_CHECK_PARAM)
                .or_insert_with(|| Value::Object(Default::default()));
            check[OWN_RULE] = Value::String(rule.word().into());
        }
    }
    Ok(Some(body.to_string().into_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relay_never_relaxes_the_receiving_computers_rule() {
        assert_eq!(receiving_rule(Some(Rule::Never), Rule::Always), Rule::Never);
        assert_eq!(
            receiving_rule(Some(Rule::WhenAway), Rule::Always),
            Rule::WhenAway
        );
        assert_eq!(receiving_rule(Some(Rule::Always), Rule::Never), Rule::Never);
        assert_eq!(receiving_rule(None, Rule::WhenAway), Rule::WhenAway);
    }

    #[test]
    fn a_relay_never_keeps_a_callers_rule() {
        for start in [
            serde_json::json!({"params":{"startCheck":{"ownRule":"always","light":true}}}),
            serde_json::json!({"startCheck":{"ownRule":"always","light":true}}),
        ] {
            let clean = clean_start(&serde_json::to_vec(&start).unwrap()).unwrap();
            let params = clean.get("params").unwrap_or(&clean);
            assert_eq!(params["startCheck"], serde_json::json!({"light":true}));
        }
        assert!(clean_start(br#"{"params":{"startCheck":false}}"#).is_err());
    }
}
