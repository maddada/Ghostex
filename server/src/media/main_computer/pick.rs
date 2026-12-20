//! Which computer is the main one for Media Gen (`<root>/media/main-computer.json`):
//! Auto (the main computer picked in Settings > Sync, else this computer), This computer,
//! or a named connected computer.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::connected_computers::ConnectedComputer;
use crate::domain::DomainStateError;
use crate::paths::GxserverPaths;
use crate::server::AppState;
use crate::settings_sync::GroupView;

pub(crate) const SET_MEDIA_MAIN_COMPUTER_ENDPOINT: &str = "/api/setMediaMainComputer";

const GROUP_FRESH: Duration = Duration::from_secs(5);
const OLDER_FOR: Duration = Duration::from_secs(30 * 60);

static STATE: OnceLock<Weak<AppState>> = OnceLock::new();
static GROUP: Mutex<Option<(Instant, GroupView)>> = Mutex::new(None);
static OLDER: Mutex<Option<HashMap<String, Instant>>> = Mutex::new(None);

pub(crate) fn remember_state(state: &Arc<AppState>) {
    let _ = STATE.set(Arc::downgrade(state));
}

#[allow(dead_code)]
pub(crate) fn app_state() -> Option<Arc<AppState>> {
    STATE.get()?.upgrade()
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Saved {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pick: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
}

fn saved_path(paths: &GxserverPaths) -> PathBuf {
    paths.root_dir.join("media").join("main-computer.json")
}

fn load(paths: &GxserverPaths) -> Saved {
    fs::read_to_string(saved_path(paths))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn save(paths: &GxserverPaths, saved: &Saved) -> Result<(), String> {
    let path = saved_path(paths);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let temp = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(saved).map_err(|e| e.to_string())?;
    fs::write(&temp, bytes).map_err(|e| e.to_string())?;
    fs::rename(&temp, &path).map_err(|e| e.to_string())
}

fn group(state: &AppState) -> GroupView {
    let mut cached = GROUP.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((at, view)) = cached.as_ref() {
        if at.elapsed() < GROUP_FRESH {
            return view.clone();
        }
    }
    let view = crate::settings_sync::group_view(state).unwrap_or_else(|_| GroupView {
        primary: None,
        computers: Vec::new(),
    });
    *cached = Some((Instant::now(), view.clone()));
    view
}

#[derive(Clone, Debug)]
pub(crate) struct Main {
    pub(crate) server_id: String,
    pub(crate) name: String,
    pub(crate) this_computer: bool,
    pub(crate) pick: &'static str,
}

pub(crate) fn main_computer(state: &AppState) -> Main {
    let own = &state.metadata.server_id;
    let this = |pick| Main {
        server_id: own.clone(),
        name: crate::connected_computers::this_computer_name(),
        this_computer: true,
        pick,
    };
    let saved = load(&state.paths);
    match saved.pick.as_deref().map(str::trim) {
        Some("this") => this("this"),
        Some(server_id) if !server_id.is_empty() && server_id != "auto" => {
            if server_id == own {
                return this("computer");
            }
            let name = crate::connected_computers::find(server_id)
                .map(|c| c.name)
                .or(saved.name)
                .unwrap_or_else(|| server_id.to_string());
            Main {
                server_id: server_id.to_string(),
                name,
                this_computer: false,
                pick: "computer",
            }
        }
        _ => match group(state).primary {
            Some(primary) if &primary.server_id != own => Main {
                server_id: primary.server_id,
                name: primary.name,
                this_computer: false,
                pick: "auto",
            },
            _ => this("auto"),
        },
    }
}

pub(crate) enum Route {
    Here,
    There(ConnectedComputer, Main),
    Paused(String, Main),
}

pub(crate) fn offline_message(name: &str) -> String {
    format!(
        "Media Gen is paused: your Media Gen setup and gallery live on {name}, and {name} is off or can't be reached right now. Try again once {name} is back on (or change the main computer in Settings > Media Gen)."
    )
}

pub(crate) fn route(state: &AppState) -> Route {
    let main = main_computer(state);
    if main.this_computer || is_older(&main.server_id) {
        return Route::Here;
    }
    match crate::connected_computers::find(&main.server_id) {
        None => Route::Paused(offline_message(&main.name), main),
        Some(computer) if computer.waiting.is_some() => Route::Paused(
            format!(
                "Media Gen is paused: it runs on {}, and the link to {} still waits for approval in Settings > Devices > Saved computers.",
                main.name, main.name
            ),
            main,
        ),
        Some(computer) if !computer.agent_access => Route::Paused(
            format!(
                "Media Gen is paused: it runs on {}. {}",
                main.name,
                crate::connected_computers::access_off_message(&computer)
            ),
            main,
        ),
        Some(computer) => Route::There(computer, main),
    }
}

pub(crate) fn mark_older(server_id: &str) {
    OLDER
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(HashMap::new)
        .insert(server_id.to_string(), Instant::now());
}

pub(crate) fn is_older(server_id: &str) -> bool {
    OLDER
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|older| older.get(server_id))
        .is_some_and(|at| at.elapsed() < OLDER_FOR)
}

fn choices(state: &AppState) -> Vec<Value> {
    let own = &state.metadata.server_id;
    let mut seen = std::collections::HashSet::new();
    let mut out = vec![json!({
        "serverId": own,
        "name": crate::connected_computers::this_computer_name(),
        "thisComputer": true,
        "connected": true,
    })];
    seen.insert(own.clone());

    for c in crate::connected_computers::list() {
        if seen.insert(c.server_id.clone()) {
            out.push(json!({
                "serverId": c.server_id,
                "name": c.name,
                "thisComputer": false,
                "connected": c.waiting.is_none(),
            }));
        }
    }
    for c in group(state).computers {
        if seen.insert(c.server_id.clone()) {
            out.push(json!({
                "serverId": c.server_id,
                "name": c.name,
                "thisComputer": false,
                "connected": false,
            }));
        }
    }
    out
}

pub(crate) fn status_json(state: &AppState) -> Value {
    let main = main_computer(state);
    let sync_main = group(state).primary.map(|p| {
        json!({
            "serverId": p.server_id,
            "name": p.name,
        })
    });
    let (state_str, message) = match route(state) {
        Route::Here if !main.this_computer => (
            "older",
            format!(
                "{} runs an older Ghostex without Media Gen. This computer is using its own Media Gen setup.",
                main.name
            ),
        ),
        Route::Here => (
            "here",
            "API keys, model defaults, and your Media Gen gallery live on this computer. Your other computers use this computer automatically.".to_string(),
        ),
        Route::There(_, _) => (
            "there",
            format!(
                "API keys, model defaults, and your Media Gen gallery live on {}. Changes and generations here are saved on {} so you only set up once.",
                main.name, main.name
            ),
        ),
        Route::Paused(msg, _) => ("paused", msg),
    };
    json!({
        "serverId": main.server_id,
        "name": main.name,
        "thisComputer": main.this_computer,
        "pick": main.pick,
        "state": state_str,
        "message": message,
        "syncMain": sync_main,
        "choices": choices(state),
    })
}

pub(crate) fn set_media_main_computer(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let pick = params
        .get("pick")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("auto");
    let saved = match pick {
        "" | "auto" => Saved {
            pick: Some("auto".to_string()),
            name: None,
        },
        "this" => Saved {
            pick: Some("this".to_string()),
            name: None,
        },
        server_id => {
            let name = crate::connected_computers::find(server_id)
                .map(|c| c.name)
                .or_else(|| {
                    group(state)
                        .computers
                        .into_iter()
                        .find(|c| c.server_id == server_id)
                        .map(|c| c.name)
                });
            Saved {
                pick: Some(server_id.to_string()),
                name,
            }
        }
    };
    save(&state.paths, &saved).map_err(|e| DomainStateError {
        code: "internalError",
        message: format!("Couldn't save Media Gen main computer: {e}"),
    })?;
    Ok(json!({ "mediaMain": status_json(state) }))
}
