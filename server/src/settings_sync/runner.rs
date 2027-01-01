//! Trades entries with every connected computer: every few seconds, and right after a local edit.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::Notify;

use crate::connected_computers::ConnectedComputer;
use crate::server::AppState;

use super::engine::{now_ms, with_engine};
use super::exchange::{ask, broadcast_notes, broadcast_spaces_named_apart, Asked};

/// How often every connected computer is asked when nothing changed here.
const EXCHANGE_EVERY: Duration = Duration::from_secs(15);
/// How long an edit waits for the ones right after it before they go out together.
const EDIT_SETTLE: Duration = Duration::from_millis(800);
/// Short coalesce for an active-computer presence nudge so connected computers hear right away.
const PRESENCE_SETTLE: Duration = Duration::from_millis(100);
/// A computer whose gxserver has no settings sync is asked again after this long.
const UNSUPPORTED_RETRY_MS: u64 = 10 * 60 * 1000;

fn wake() -> &'static Notify {
    static WAKE: OnceLock<Notify> = OnceLock::new();
    WAKE.get_or_init(Notify::new)
}

fn presence_wake() -> &'static Notify {
    static WAKE: OnceLock<Notify> = OnceLock::new();
    WAKE.get_or_init(Notify::new)
}

/// A local edit to something that syncs: trade with the connected computers soon.
pub(crate) fn nudge_settings_sync() {
    wake().notify_one();
}

/// Recent Ghostex interaction here: share our active presence with connected computers right away.
pub(crate) fn nudge_presence_sync() {
    presence_wake().notify_one();
}

struct PeerExchangeGuard {
    in_flight: Arc<Mutex<HashSet<String>>>,
    server_id: String,
}

impl Drop for PeerExchangeGuard {
    fn drop(&mut self) {
        self.in_flight
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&self.server_id);
    }
}

pub(crate) fn start_settings_sync(state: Arc<AppState>) {
    let in_flight: Arc<Mutex<HashSet<String>>> = Arc::new(Mutex::new(HashSet::new()));
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        let mut tick = crate::ticks::steady_interval(EXCHANGE_EVERY);
        loop {
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = tick.tick() => {}
                () = wake().notified() => tokio::time::sleep(EDIT_SETTLE).await,
                () = presence_wake().notified() => tokio::time::sleep(PRESENCE_SETTLE).await,
            }
            let round_state = state.clone();
            let Ok(Some((due, body))) =
                tokio::task::spawn_blocking(move || prepare_round(&round_state)).await
            else {
                continue;
            };
            let body = Arc::new(body);
            for (computer, probe) in due {
                let admitted = in_flight
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .insert(computer.server_id.clone());
                if !admitted {
                    continue;
                }
                let guard = PeerExchangeGuard {
                    in_flight: in_flight.clone(),
                    server_id: computer.server_id.clone(),
                };
                let peer_state = state.clone();
                let peer_body = body.clone();
                tokio::task::spawn_blocking(move || {
                    let _guard = guard;
                    exchange_peer(&peer_state, &computer, probe, &peer_body);
                });
            }
        }
    });
}

/// Local export and peer due-list preparation (no network I/O).
pub(crate) fn prepare_round(
    state: &AppState,
) -> Option<(Vec<(ConnectedComputer, Option<Value>)>, Value)> {
    let computers: Vec<ConnectedComputer> = crate::connected_computers::list()
        .into_iter()
        .filter(|computer| computer.agent_access && !computer.base_url.is_empty())
        .collect();
    // With nobody to trade with, this computer's own edits are still taken in, so the entries
    // (and the baseline they are compared with) follow what the user does here.
    let request = with_engine(state, |engine| {
        engine.export_and_greet_app()?;
        let now = now_ms();
        let due: Vec<ConnectedComputer> = computers
            .iter()
            .filter(|computer| !engine.removed(&computer.server_id))
            .filter(|computer| {
                engine
                    .store
                    .peers
                    .get(&computer.server_id)
                    .is_none_or(|peer| peer.unsupported_until_ms <= now)
            })
            .cloned()
            .collect();
        let categories = engine.enabled_categories();
        // The fingerprint each computer is asked with first, over what both sync as of last time.
        let probes: Vec<(ConnectedComputer, Option<Value>)> = due
            .into_iter()
            .map(|computer| {
                let probe = engine
                    .store
                    .peers
                    .get(&computer.server_id)
                    .filter(|peer| peer.met && !peer.categories.is_empty())
                    .map(|peer| {
                        json!({
                            "serverId": engine.server_id,
                            "name": engine.name,
                            "probe": true,
                            "categories": categories,
                            "digest": engine.digest_with(&peer.categories),
                        })
                    });
                (computer, probe)
            })
            .collect();
        Ok((
            probes,
            json!({
                "serverId": engine.server_id,
                "name": engine.name,
                "digest": engine.digest(),
                "categories": categories,
                "entries": engine.outgoing(),
            }),
        ))
    });
    request.ok()
}

/// One peer's settings and presence exchange, run on its own blocking task so a slow or
/// unreachable computer never delays healthy computers.
fn exchange_peer(
    state: &AppState,
    computer: &ConnectedComputer,
    probe: Option<Value>,
    body: &Value,
) {
    let outgoing_active_age_ms = state
        .client_presence
        .active_age_ms_excluding(Some(&computer.server_id));
    // CDXC:SettingsSync 2026-11-07 WHY:
    // Skills carry their files, so the whole set going both ways every 15 seconds became megabytes. A round first sends only a fingerprint of what both computers sync; the entries go only when it differs. A gxserver from before this answers the fingerprint as an empty exchange, and the full one follows.
    if let Some(mut probe) = probe {
        if let Some(age_ms) = outgoing_active_age_ms {
            if let Some(object) = probe.as_object_mut() {
                object.insert("activeAgeMs".to_string(), json!(age_ms));
            }
        }
        match ask(computer, &probe) {
            Asked::Answered(answer) => {
                if let Some(age_ms) = answer.get("activeAgeMs").and_then(Value::as_u64) {
                    state
                        .client_presence
                        .record_peer_activity(&computer.server_id, age_ms);
                }
                if answer.get("same").and_then(Value::as_bool) == Some(true) {
                    let _ = with_engine(state, |engine| {
                        let record = engine
                            .store
                            .peers
                            .entry(computer.server_id.clone())
                            .or_default();
                        let now = now_ms();
                        if now.abs_diff(record.last_sync_ms) >= 60_000 {
                            record.last_sync_ms = now;
                        }
                        record.refused = None;
                        Ok(())
                    });
                    return;
                }
            }
            Asked::Removed(message) => {
                let _ = with_engine(state, |engine| {
                    let record = engine
                        .store
                        .peers
                        .entry(computer.server_id.clone())
                        .or_default();
                    record.name = computer.name.clone();
                    record.refused = Some(message);
                    Ok(())
                });
                return;
            }
            Asked::Unsupported => {
                let _ = with_engine(state, |engine| {
                    let record = engine
                        .store
                        .peers
                        .entry(computer.server_id.clone())
                        .or_default();
                    record.name = computer.name.clone();
                    record.unsupported_until_ms = now_ms() + UNSUPPORTED_RETRY_MS;
                    Ok(())
                });
                return;
            }
            // The lightweight probe failed or timed out: do not spend another 30 s sending the
            // full payload in the same round.
            Asked::Failed => return,
        }
    }
    let mut peer_body = body.clone();
    if let Some(age_ms) = outgoing_active_age_ms {
        if let Some(object) = peer_body.as_object_mut() {
            object.insert("activeAgeMs".to_string(), json!(age_ms));
        }
    }
    let asked = ask(computer, &peer_body);
    if let Asked::Answered(ref answer) = asked {
        if let Some(age_ms) = answer.get("activeAgeMs").and_then(Value::as_u64) {
            state
                .client_presence
                .record_peer_activity(&computer.server_id, age_ms);
        }
    }
    let notes = with_engine(state, |engine| {
        let now = now_ms();
        let record = engine
            .store
            .peers
            .entry(computer.server_id.clone())
            .or_default();
        record.name = computer.name.clone();
        let first = !record.met;
        match asked {
            Asked::Answered(answer) => {
                record.last_sync_ms = now;
                record.met = true;
                record.refused = None;
                let entries = answer
                    .get("entries")
                    .cloned()
                    .and_then(|entries| serde_json::from_value(entries).ok())
                    .unwrap_or_default();
                let name = answer
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or(&computer.name)
                    .to_string();
                record.categories = answer
                    .get("categories")
                    .and_then(Value::as_array)
                    .map(|list| {
                        list.iter()
                            .filter_map(|prefix| prefix.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                let notes = engine.merge(entries, first);
                engine.welcome(&computer.server_id, &name);
                engine.import()?;
                Ok((notes, engine.spaces_named_apart))
            }
            Asked::Removed(message) => {
                record.refused = Some(message);
                Ok((Vec::new(), false))
            }
            Asked::Unsupported => {
                record.unsupported_until_ms = now + UNSUPPORTED_RETRY_MS;
                Ok((Vec::new(), false))
            }
            // Not reachable right now: the next round tries again.
            Asked::Failed => Ok((Vec::new(), false)),
        }
    });
    if let Ok((notes, named_apart)) = notes {
        broadcast_notes(state, &notes);
        if named_apart {
            broadcast_spaces_named_apart(state);
        }
    }
}
