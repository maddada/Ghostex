//! Settings > Sync's calls: what syncs and with whom, Undo on a note, removing or adding back a
//! computer, and deleting a project group everywhere.

use std::sync::Arc;

use axum::http::StatusCode;
use ghostex_gx_core::settings_sync::{
    followed_settings, group_deleted_edit, is_phone_member, member_key, primary_value, removed_key,
    shared_switch_key, PRIMARY_KEY, SYNC_CATEGORIES,
};
use serde_json::{json, Value};

use crate::domain::{read_domain_rpc_params, DomainStateError};
use crate::protocol::{rpc_error, rpc_success};
use crate::server::{routed_json, AppState, RoutedResponse};

use super::engine::{app_has_had_all, now_ms, with_engine, Engine};
use super::not_seen::Seen;
use super::store::SyncNote;

pub(crate) const SETTINGS_SYNC_ENDPOINTS: &[&str] = &[
    "/api/readSettingsSync",
    "/api/undoSettingsSyncChange",
    "/api/removeSettingsSyncComputer",
    "/api/restoreSettingsSyncComputer",
    "/api/deleteSyncedProjectGroup",
    "/api/setSettingsSyncPrimary",
    "/api/answerSettingsSyncOffer",
    "/api/restoreSettingsSyncBackup",
    "/api/previewSettingsSync",
    "/api/turnOnSettingsSync",
    STOP_ENDPOINT,
];

/// Turns every Sync switch off before a reset (follow_main.rs `stop_sharing`).
pub(crate) const STOP_ENDPOINT: &str = "/api/stopSettingsSync";

/// `caller_is_user`: `Principal::is_users_own_caller`. What only the user does is in for_the_user.rs.
pub(crate) fn handle_settings_sync_http(
    state: &AppState,
    caller_is_user: bool,
    endpoint_path: String,
    request_id: String,
    body: &Value,
) -> RoutedResponse {
    let params = match read_domain_rpc_params(body) {
        Ok(params) => Value::Object(params),
        Err(error) => {
            return routed_json(
                Some(endpoint_path),
                StatusCode::BAD_REQUEST,
                rpc_error("badRequest", error.message, Some(request_id)),
            );
        }
    };
    let text = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    // What the user has said yes to (not_seen.rs).
    let seen = Seen::of(params.get("seen"));
    let may_write = |engine: &Engine<'_>, key: &str, value: Option<&Value>| {
        if caller_is_user {
            return Ok(());
        }
        engine.refuse_to_start_following(key, value)
    };
    let may_turn_on = |engine: &Engine<'_>, keys: &[String]| {
        SYNC_CATEGORIES
            .iter()
            .filter(|category| keys.iter().any(|key| key == category.setting_key))
            .try_for_each(|category| {
                may_write(
                    engine,
                    &shared_switch_key(category),
                    Some(&Value::Bool(true)),
                )
            })
    };
    let result = with_engine(state, |engine| match endpoint_path.as_str() {
        "/api/undoSettingsSyncChange" => {
            let id = text("id").ok_or_else(|| DomainStateError::bad_request("id is required."))?;
            let note = engine
                .store
                .notes
                .iter()
                .find(|note| note.conflict.id == id)
                .cloned()
                .ok_or_else(|| DomainStateError::bad_request("That change is no longer listed."))?;
            let lost = &note.conflict.lost;
            may_write(engine, &lost.key, lost.value.as_ref())?;
            engine.export()?;
            engine.edit(&note.conflict.lost.key, note.conflict.lost.value.clone());
            if let Some(listed) = engine
                .store
                .notes
                .iter_mut()
                .find(|known| known.conflict.id == id)
            {
                listed.undone = true;
            }
            engine.import()?;
            Ok(json!({ "undone": true }))
        }
        "/api/removeSettingsSyncComputer" | "/api/restoreSettingsSyncComputer" => {
            let server_id = text("serverId")
                .filter(|id| {
                    (crate::connected_computers::is_server_id(id)
                        || ghostex_gx_core::settings_sync::is_phone_member(id))
                        && *id != engine.server_id
                })
                .ok_or_else(|| {
                    DomainStateError::bad_request(
                        "serverId must be another computer's server id or a phone's id.",
                    )
                })?;
            let value = (endpoint_path == "/api/removeSettingsSyncComputer")
                .then(|| json!({ "by": engine.name }));
            may_write(engine, &removed_key(&server_id), value.as_ref())?;
            if value.is_none() && engine.is_removed_main(&server_id) {
                if let Some(list) = engine.look_first(&seen, &[], Some(&server_id))? {
                    return Ok(look_again(list));
                }
            }
            engine.edit(&removed_key(&server_id), value);
            Ok(status(engine))
        }
        "/api/setSettingsSyncPrimary" => {
            let server_id = text("serverId");
            let pick = server_id.as_deref().map(|id| primary_value(id, ""));
            may_write(engine, PRIMARY_KEY, pick.as_ref())?;
            Ok(match set_primary(engine, server_id, &seen)? {
                Some(list) => look_again(list),
                None => status(engine),
            })
        }
        "/api/answerSettingsSyncOffer" => {
            let accept = params
                .get("accept")
                .and_then(Value::as_bool)
                .ok_or_else(|| {
                    DomainStateError::bad_request("accept is required (true or false).")
                })?;
            if text("offer").as_deref() == Some("everythingElse") {
                engine.store.everything_else_decided = true;
            } else {
                if accept {
                    let all: Vec<String> = SYNC_CATEGORIES
                        .iter()
                        .map(|category| category.setting_key.to_string())
                        .collect();
                    may_turn_on(engine, &all)?;
                    if let Some(list) = engine.look_first(&seen, &all, None)? {
                        return Ok(look_again(list));
                    }
                }
                engine.answer_all_on_offer(accept)?;
            }
            Ok(status(engine))
        }
        "/api/restoreSettingsSyncBackup" => {
            if !engine.go_back()? {
                return Err(DomainStateError::bad_request(
                    "There is no backup of this computer's settings to restore.",
                ));
            }
            Ok(status(engine))
        }
        "/api/previewSettingsSync" => {
            engine.fresh_report = true;
            engine.export()?;
            Ok(engine.preview(&switches(&params), text("mainServerId")))
        }
        "/api/turnOnSettingsSync" => {
            let switches = switches(&params);
            may_turn_on(engine, &switches)?;
            if let Some(list) = engine.look_first(&seen, &switches, None)? {
                return Ok(look_again(list));
            }
            engine.turn_on(&switches)?;
            Ok(status(engine))
        }
        STOP_ENDPOINT => Ok(json!({ "stopped": engine.stop_sharing()? })),
        "/api/deleteSyncedProjectGroup" => {
            let group = text("collectionId")
                .ok_or_else(|| DomainStateError::bad_request("collectionId is required."))?;
            engine.export()?;
            let (key, value) = group_deleted_edit(&group);
            engine.edit(&key, value);
            engine.import()?;
            Ok(json!({ "deleted": true }))
        }
        _ => {
            if text("shown").as_deref() == Some("syncNotSeen") {
                engine.not_seen_was_told();
            }
            Ok(status(engine))
        }
    });
    let picked = |answer: &Value| answer.get(LOOK_AGAIN).is_none();
    if endpoint_path == "/api/setSettingsSyncPrimary" && result.as_ref().is_ok_and(picked) {
        crate::gbots::main_computer_picked(state);
    }
    super::nudge_settings_sync();
    match result {
        Ok(result) => routed_json(
            Some(endpoint_path),
            StatusCode::OK,
            rpc_success(request_id, result),
        ),
        Err(error) => routed_json(
            Some(endpoint_path),
            match error.code {
                "badRequest" => StatusCode::BAD_REQUEST,
                "forbidden" => StatusCode::FORBIDDEN,
                _ => StatusCode::INTERNAL_SERVER_ERROR,
            },
            rpc_error(error.code, error.message, Some(request_id)),
        ),
    }
}

/// Why a reset ended before anything was reset, while the switches were off already.
const RESET_GAVE_UP: &str = "It took too long, so nothing was reset, but Sync is off now. Try again, or turn it back on in Settings > Sync.";

/// The answer to [`STOP_ENDPOINT`], once the app has saved the switches it was handed, the last
/// time off.
///
/// CDXC:SettingsSync 2026-12-30 WHY:
/// The app saves the defaults of a reset as soon as this answers. A switch that went on a moment before can still be on its way to the app then. Saved after the defaults, it counts as turned on by hand, and on the main computer the next round hands the defaults to every other computer. So the answer waits until that one and the "off" behind it are saved; without an answer in time nothing is reset, and as the switches are off by then, the answer says that too.
pub(crate) fn once_the_app_has_it(
    state: Arc<AppState>,
    request_id: String,
    answer: RoutedResponse,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = RoutedResponse> + Send>> {
    Box::pin(async move {
        if app_has_had_all(&state).await {
            return answer;
        }
        let stopped = crate::server::blocking_section(move || {
            with_engine(&state, |engine| Ok(!engine.other_computers().is_empty()))
        });
        let why = match stopped.await {
            Ok(false) => "It took too long. Try again.",
            _ => RESET_GAVE_UP,
        };
        routed_json(
            Some(STOP_ENDPOINT.to_string()),
            StatusCode::GATEWAY_TIMEOUT,
            rpc_error("timeout", why, Some(request_id)),
        )
    })
}

/// The Sync switches a call names (`switches`: their settings keys).
fn switches(params: &Value) -> Vec<String> {
    params
        .get("switches")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|key| key.as_str().map(str::to_string))
        .collect()
}

const LOOK_AGAIN: &str = "lookAgain";

/// The answer to a yes that was given to another list than this one: nothing was changed.
pub(crate) fn look_again(list: Value) -> Value {
    json!({ LOOK_AGAIN: list })
}

/// Picks the primary (main) computer, or none for an empty or missing `server_id`. Answers with
/// what it would change, and picks nothing, when that isn't what the user has `seen`.
fn set_primary(
    engine: &mut Engine<'_>,
    server_id: Option<String>,
    seen: &Seen,
) -> Result<Option<Value>, DomainStateError> {
    // This computer joins the group first, so it can be picked before its first sync round.
    engine.export()?;
    if let Some(server_id) = &server_id {
        if let Some(list) = engine.look_first(seen, &[], Some(server_id))? {
            return Ok(Some(list));
        }
    }
    let value = match server_id {
        None => None,
        Some(server_id) => {
            let name = engine
                .store
                .entries
                .get(&member_key(&server_id))
                .and_then(|entry| entry.value.as_ref())
                .and_then(|member| member.get("name"))
                .and_then(Value::as_str)
                .map(str::to_string)
                .filter(|_| !is_phone_member(&server_id) && !engine.removed(&server_id))
                .ok_or_else(|| {
                    DomainStateError::bad_request(
                        "serverId must be one of your computers in Settings > Sync.",
                    )
                })?;
            Some(primary_value(&server_id, &name))
        }
    };
    engine.edit(PRIMARY_KEY, value);
    engine.import()?;
    Ok(None)
}

/// Picks the main computer from GBots (`/api/gbots` `mainPick`): the same pick as Settings >
/// Sync's, so it holds on every computer and phone.
pub(crate) fn set_main_computer(
    state: &AppState,
    server_id: Option<String>,
    seen: &Seen,
) -> Result<Option<Value>, DomainStateError> {
    let result = with_engine(state, |engine| set_primary(engine, server_id, seen));
    super::nudge_settings_sync();
    result
}

/// What Settings > Sync shows.
fn status(engine: &Engine<'_>) -> Value {
    let connected: Vec<String> = crate::connected_computers::list()
        .into_iter()
        .filter(|computer| computer.agent_access)
        .map(|computer| computer.server_id)
        .collect();
    let categories: Vec<Value> = SYNC_CATEGORIES
        .iter()
        .map(|category| {
            json!({
                "id": category.prefix,
                "settingKey": category.setting_key,
                "label": category.label,
                "available": category.available,
                "enabled": engine.enabled(&format!("{}/", category.prefix)),
            })
        })
        .collect();
    let mut computers: Vec<Value> = Vec::new();
    for (key, entry) in engine.store.entries.range("group/member/".to_string()..) {
        let Some(server_id) = key.strip_prefix("group/member/") else {
            break;
        };
        let Some(member) = &entry.value else {
            continue;
        };
        let peer = engine.store.peers.get(server_id);
        computers.push(json!({
            "serverId": server_id,
            "name": member.get("name").and_then(Value::as_str).unwrap_or(server_id),
            "thisComputer": server_id == engine.server_id,
            "phone": ghostex_gx_core::settings_sync::is_phone_member(server_id),
            "connected": connected.iter().any(|id| id == server_id),
            "lastSyncMs": peer.map(|peer| peer.last_sync_ms).filter(|ms| *ms > 0),
            "removed": engine.removed(server_id),
            // Added back, the others follow it again: Settings > Sync shows what changes first.
            "wasMain": engine.is_removed_main(server_id),
            "refusedHere": peer.and_then(|peer| peer.refused.clone()),
        }));
    }
    let notes: Vec<Value> = engine
        .store
        .notes
        .iter()
        .rev()
        .map(|note| note_view(note, &engine.server_id))
        .collect();
    let moves: Vec<Value> = engine
        .store
        .moves
        .iter()
        .rev()
        .map(|note| json!({ "text": note.text, "atMs": note.at_ms }))
        .collect();
    // Older apps read only the fields above; `primary` is new and optional, so an older desktop
    // shows today's page.
    let primary = engine.primary().map(|primary| {
        let peer = engine.store.peers.get(&primary.server_id);
        json!({
            "serverId": primary.server_id,
            "name": primary.name,
            "thisComputer": primary.server_id == engine.server_id,
            "connected": connected.iter().any(|id| *id == primary.server_id),
            "lastSyncMs": peer.map(|peer| peer.last_sync_ms).filter(|ms| *ms > 0),
            "followedSettings": followed_settings(&engine.store.entries),
        })
    });
    // `offerAllOn` and `followBackup` are new and optional too (follow_main.rs).
    let follow = engine.follow_main_status();
    json!({
        "offerAllOn": follow["offerAllOn"],
        "offerEverythingElse": follow["offerEverythingElse"],
        "followBackup": follow["followBackup"],
        "primary": primary,
        "moves": moves,
        "serverId": engine.server_id,
        "name": engine.name,
        "categories": categories,
        "computers": computers,
        "notes": notes,
        "nowMs": now_ms(),
    })
}

/// A note as clients show it.
pub(super) fn note_view(note: &SyncNote, server_id: &str) -> Value {
    json!({
        "id": note.conflict.id,
        "text": note.text,
        "keptOn": note.conflict.kept.origin_name,
        "lostOn": note.conflict.lost.origin_name,
        "lostHere": note.conflict.lost.origin == server_id,
        "atMs": note.at_ms,
        "undone": note.undone,
    })
}
