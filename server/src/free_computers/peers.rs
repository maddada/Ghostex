//! Asks the connected computers for their readings and puts this user's rules on top.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use serde_json::{json, Map, Value};

use super::presence::{now_ms, Use};
use super::rules::{new_work, refusal, Claim, ComputerRules, NewWork, Rule, Seen};
use super::view;
use crate::server::AppState;

/// A computer that does not answer in this long is shown with what it said last.
const ANSWER_WITHIN: Duration = Duration::from_secs(5);
/// A reading older than this is shown as old and never counts as free.
pub(super) const OLD_AFTER_MS: i64 = 60_000;
/// Readings this fresh are not asked for again, so a page and an agent asking together ask once.
const ASK_AGAIN_AFTER_MS: i64 = 5_000;

#[derive(Clone, Debug)]
enum Said {
    Reading(Value),
    /// It answered that it does not know the question.
    OlderGhostex,
}

#[derive(Clone, Debug)]
struct Heard {
    name: String,
    said: Said,
    at: i64,
}

fn heard() -> MutexGuard<'static, BTreeMap<String, Heard>> {
    static HEARD: OnceLock<Mutex<BTreeMap<String, Heard>>> = OnceLock::new();
    HEARD
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Whether an error says the other gxserver has no such endpoint: refused by its own list, not
/// known at all, or not taken by an older computer over an approved link.
fn is_older(error: &str) -> bool {
    error.contains(super::READ_ENDPOINT)
        && (error.contains("can't use") || error.contains("No gxserver endpoint"))
        || error.contains("isn't available over a computer pair")
        || crate::connected_computers::asks_for_update(error)
}

/// Asks one computer and keeps what it says. No answer keeps its last reading, but not that it needs
/// an update: it may be off now.
#[crate::one_copy]
async fn ask(state: Arc<AppState>, server_id: String, name: String, probe: bool) {
    let path = format!(
        "{}{}",
        crate::connected_computers::relay_base_url("", &server_id),
        super::READ_ENDPOINT
    );
    let params = if probe {
        json!({ "probe": true })
    } else {
        json!({})
    };
    let answer = tokio::time::timeout(
        ANSWER_WITHIN,
        crate::server::internal_rpc(&state, &path, params),
    )
    .await;
    let said = match answer {
        Ok(Ok(answer)) if answer["reading"].is_object() => Said::Reading(answer["reading"].clone()),
        Ok(Err(error)) if is_older(&error) => Said::OlderGhostex,
        _ => {
            let mut heard = heard();
            if heard
                .get(&server_id)
                .is_some_and(|heard| matches!(heard.said, Said::OlderGhostex))
            {
                heard.remove(&server_id);
            }
            return;
        }
    };
    if let Said::Reading(reading) = &said {
        crate::agent_controls::wake::remember(&state, &server_id, &name, reading);
    }
    let at = now_ms();
    heard().insert(server_id, Heard { name, said, at });
}

/// Whether the computer answers now, an older Ghostex included.
pub(crate) async fn answers(state: &Arc<AppState>, server_id: &str, name: &str) -> bool {
    let since = now_ms();
    ask(state.clone(), server_id.to_string(), name.to_string(), true).await;
    heard()
        .get(server_id)
        .is_some_and(|heard| heard.at >= since)
}

/// Asks every connected computer agents may use, all at once.
async fn ask_all(state: &Arc<AppState>) {
    let now = now_ms();
    let mut asked = tokio::task::JoinSet::new();
    for computer in crate::connected_computers::list() {
        if computer.server_id == state.metadata.server_id
            || !computer.agent_access
            || computer.waiting_message().is_some()
            || crate::connected_computers::relay_in_cooldown(
                &computer.server_id,
                super::READ_ENDPOINT,
            )
        {
            continue;
        }
        if heard()
            .get(&computer.server_id)
            .is_some_and(|heard| now - heard.at < ASK_AGAIN_AFTER_MS)
        {
            continue;
        }
        asked.spawn(ask(state.clone(), computer.server_id, computer.name, false));
    }
    while asked.join_next().await.is_some() {}
}

/// Asks one computer unless it said something in the last few seconds.
///
/// Called from the pre-start admission gate (`start.rs::relay_refusal`), so it probes even during
/// background read cooldown to avoid stale or missing readings blocking or bypassing start rules.
pub(super) async fn ask_if_old(state: &Arc<AppState>, server_id: &str) {
    let fresh = heard()
        .get(server_id)
        .is_some_and(|heard| now_ms() - heard.at < ASK_AGAIN_AFTER_MS);
    if !fresh {
        let name = heard().get(server_id).map(|heard| heard.name.clone());
        ask(
            state.clone(),
            server_id.to_string(),
            name.unwrap_or_default(),
            true,
        )
        .await;
    }
}

/// What a start may rely on: a reading less than a minute old, or that there is none.
fn seen(heard: Option<&Heard>) -> Seen {
    match heard {
        Some(Heard {
            said: Said::Reading(reading),
            at,
            ..
        }) if view::age_ms(reading, *at) < OLD_AFTER_MS => seen_reading(reading),
        Some(Heard {
            said: Said::OlderGhostex,
            ..
        }) => Seen::OlderGhostex,
        _ => Seen::Silent,
    }
}

pub(super) fn seen_reading(reading: &Value) -> Seen {
    Seen::Reading {
        state: Use::from_word(reading["state"].as_str().unwrap_or_default()),
        since: reading["since"].as_i64(),
        memory_free: reading["memoryFreeBytes"].as_u64(),
        storage_free: reading["storageFreeBytes"].as_u64(),
    }
}

/// What a computer was last heard to say, without asking it again.
pub(super) fn last_seen(server_id: &str) -> Seen {
    seen(heard().get(server_id))
}

/// How much more work a computer could take: the tighter of its free processor and free memory,
/// in agents (two processors and 4 GB each). A laptop running on its battery comes last.
fn room(reading: &Value) -> f64 {
    let cores = reading["cores"].as_f64().unwrap_or(1.0);
    let busy = reading["cpuPercent"].as_f64().unwrap_or(50.0) / 100.0;
    let memory = reading["memoryFreeBytes"].as_f64().unwrap_or(0.0) / (1u64 << 30) as f64;
    let room = (cores * (1.0 - busy) / 2.0).min(memory / 4.0);
    if reading["pluggedIn"] == false {
        room / 100.0
    } else {
        room
    }
}

struct Row<'a> {
    server_id: &'a str,
    name: &'a str,
    local: bool,
    /// Connected now, with agents allowed in.
    reachable: Result<(), &'static str>,
    heard: Option<Heard>,
}

fn row(rules: &ComputerRules, row: Row<'_>) -> Value {
    let rule = rules.rule(row.server_id, row.name, row.local);
    let seen = match row.reachable {
        Ok(()) => seen(row.heard.as_ref()),
        Err(_) => Seen::Silent,
    };
    let work = match row.reachable {
        _ if rule == Rule::Never => NewWork::No(super::rules::REASON_RULE),
        Err(reason) => NewWork::No(reason),
        Ok(()) => new_work(rules, row.server_id, row.name, row.local, &seen),
    };
    let reading = match &row.heard {
        Some(Heard {
            said: Said::Reading(reading),
            ..
        }) => Some(reading),
        _ => None,
    };
    let age = reading
        .zip(row.heard.as_ref())
        .map(|(reading, heard)| view::age_ms(reading, heard.at));
    let last_seen = || match (&row.heard, age) {
        (Some(heard), Some(age)) => {
            format!("Last seen {}", view::clock(heard.at.min(now_ms() - age)))
        }
        _ => "Not connected".to_string(),
    };
    let line = match (&seen, row.reachable) {
        (_, Err("agent access is off")) => "Agent access is off".to_string(),
        (_, Err(_)) => last_seen(),
        (Seen::Reading { state, since, .. }, _) => view::status_line(*state, *since, rule, &work),
        (Seen::OlderGhostex, _) => "Update Ghostex there to see if it's in use".to_string(),
        (Seen::Silent, _) => last_seen(),
    };
    let current = matches!(seen, Seen::Reading { .. });
    let say = |light: bool| {
        let claim = Claim {
            light,
            release_install: false,
        };
        refusal(rules, row.server_id, row.name, row.local, &seen, claim)
    };
    json!({
        "serverId": row.server_id,
        "name": row.name,
        "local": row.local,
        "reachable": row.reachable.is_ok(),
        "olderGhostex": matches!(seen, Seen::OlderGhostex),
        "rule": rule.word(),
        "ruleLabel": rule.label(),
        "ruleChosen": rules.chosen(row.server_id, row.name).is_some(),
        "newWork": work.word(),
        "reason": work.reason(),
        // Free for any work, by a reading from the last minute; what an agent may pick by itself.
        "free": current && work == NewWork::Yes,
        "state": if current { reading.map(|r| r["state"].clone()) } else { None },
        "since": if current { reading.map(|r| r["since"].clone()) } else { None },
        "line": line,
        "facts": if current { reading.map(view::facts).unwrap_or_default() } else { Vec::new() },
        "room": if current { reading.map(room) } else { None },
        "ageMs": age,
        "reading": reading,
        // Why a start that names it is refused: any work, and light work.
        "refusal": say(false),
        "lightRefusal": say(true),
    })
}

/// `/api/listComputerStates`: this computer first, then every connected one, the freest first.
/// `{ cached: true }` answers from what was heard before; `{ coordinator: { projectId, sessionId } }`
/// goes by that coordinator's own rules.
pub(crate) async fn list_computer_states(
    state: &Arc<AppState>,
    params: &Map<String, Value>,
) -> Value {
    if params.get("cached").and_then(Value::as_bool) != Some(true) {
        ask_all(state).await;
    }
    let blocking = state.clone();
    let key = |name: &str| params.get("coordinator")?.get(name)?.as_str();
    let coordinator = key("projectId")
        .zip(key("sessionId"))
        .map(|(project, session)| (project.to_string(), session.to_string()));
    tokio::task::spawn_blocking(move || rows(&blocking, coordinator.as_ref()))
        .await
        .unwrap_or_else(|_| json!({ "computers": [] }))
}

fn rows(state: &AppState, coordinator: Option<&(String, String)>) -> Value {
    let own_id = state.metadata.server_id.as_str();
    let Ok((rules, _)) = super::start::rules_for(state, coordinator, own_id) else {
        return json!({ "computers": [], "error": super::RULES_UNAVAILABLE });
    };
    let own_name = crate::connected_computers::this_computer_name();
    let known = heard().clone();
    let mut rows = vec![row(
        &rules,
        Row {
            server_id: own_id,
            name: &own_name,
            local: true,
            reachable: Ok(()),
            heard: Some(Heard {
                name: own_name.clone(),
                said: Said::Reading(super::own_reading(state)),
                at: now_ms(),
            }),
        },
    )];
    let connected = crate::connected_computers::list();
    let mut others: Vec<Value> = connected
        .iter()
        .filter(|computer| computer.server_id != own_id)
        .map(|computer| {
            row(
                &rules,
                Row {
                    server_id: &computer.server_id,
                    name: &computer.name,
                    local: false,
                    reachable: if computer.waiting_message().is_some() {
                        Err("waiting for your approval")
                    } else if computer.agent_access {
                        Ok(())
                    } else {
                        Err("agent access is off")
                    },
                    heard: known.get(&computer.server_id).cloned(),
                },
            )
        })
        .collect();
    // Heard from since gxserver started, and not connected now.
    others.extend(
        known
            .iter()
            .filter(|(id, _)| {
                id.as_str() != own_id && !connected.iter().any(|c| &c.server_id == *id)
            })
            .map(|(id, heard)| {
                row(
                    &rules,
                    Row {
                        server_id: id,
                        name: &heard.name,
                        local: false,
                        reachable: Err("offline"),
                        heard: Some(heard.clone()),
                    },
                )
            }),
    );
    others.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    rows.extend(others);
    json!({ "computers": rows })
}
