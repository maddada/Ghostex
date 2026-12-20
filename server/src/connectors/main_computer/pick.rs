//! Which computer is the main one for connectors, and whether this computer can reach it now.
//! The choice is this computer's own (`<gxserver root>/connectors/main-computer.json`): Auto (the
//! main computer picked in Settings > Sync, else this computer), This computer, or a named one.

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

pub(crate) const SET_CONNECTORS_MAIN_COMPUTER_ENDPOINT: &str = "/api/setConnectorsMainComputer";

/// How long the Sync group is reused (its stored row can be a few megabytes).
const GROUP_FRESH: Duration = Duration::from_secs(5);
/// How long a main computer that answered like an older Ghostex is left alone before asking again.
const OLDER_FOR: Duration = Duration::from_secs(30 * 60);

static STATE: OnceLock<Weak<AppState>> = OnceLock::new();
static GROUP: Mutex<Option<(Instant, GroupView)>> = Mutex::new(None);
static OLDER: Mutex<Option<HashMap<String, Instant>>> = Mutex::new(None);

/// Keeps a handle on gxserver's state for the calls that only get its paths (forward.rs).
pub(crate) fn remember_state(state: &Arc<AppState>) {
    let _ = STATE.set(Arc::downgrade(state));
}

pub(super) fn app_state() -> Option<Arc<AppState>> {
    STATE.get()?.upgrade()
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Saved {
    /// `auto`, `this`, or a computer's server id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pick: Option<String>,
    /// The picked computer's name when it was picked, for while it isn't connected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
}

fn saved_path(paths: &GxserverPaths) -> PathBuf {
    paths.root_dir.join("connectors").join("main-computer.json")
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
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let temp = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(saved).map_err(|error| error.to_string())?;
    fs::write(&temp, bytes).map_err(|error| error.to_string())?;
    fs::rename(&temp, &path).map_err(|error| error.to_string())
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

/// The main computer for connectors as this computer sees it.
#[derive(Clone, Debug)]
pub(super) struct Main {
    pub(super) server_id: String,
    pub(super) name: String,
    pub(super) this_computer: bool,
    /// `auto`, `this` or `computer`: how it was chosen.
    pub(super) pick: &'static str,
}

pub(super) fn main_computer(state: &AppState) -> Main {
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
                .map(|computer| computer.name)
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

/// Where this computer's connector calls go now.
pub(super) enum Route {
    /// This computer holds the sign-ins (it is the main one, or the main one runs an older
    /// Ghostex that can't take calls).
    Here,
    /// The main computer, over the link to it.
    There(ConnectedComputer, Main),
    /// The main computer can't be reached: what to tell the agent and the page.
    Paused(String, Main),
}

/// The sentence an agent gets while the main computer is away.
pub(super) fn offline_message(name: &str) -> String {
    format!(
        "Connector tools are paused: your connectors run on {name}, your main computer for connectors, and {name} is off or can't be reached right now. Try again once {name} is back on (Settings > Connectors shows when it is)."
    )
}

pub(super) fn route(state: &AppState) -> Route {
    let main = main_computer(state);
    if main.this_computer || is_older(&main.server_id) {
        return Route::Here;
    }
    match crate::connected_computers::find(&main.server_id) {
        None => Route::Paused(offline_message(&main.name), main),
        Some(computer) if computer.waiting.is_some() => Route::Paused(
            format!(
                "Connector tools are paused: your connectors run on {name}, and the link to {name} still waits for its approval in Settings > Devices > Saved computers.",
                name = main.name
            ),
            main,
        ),
        Some(computer) if !computer.agent_access => Route::Paused(
            format!(
                "Connector tools are paused: your connectors run on {}. {}",
                main.name,
                crate::connected_computers::access_off_message(&computer)
            ),
            main,
        ),
        Some(computer) => Route::There(computer, main),
    }
}

/// The main computer answered like a Ghostex that can't take connector calls: this computer
/// uses its own connectors for a while.
pub(super) fn mark_older(server_id: &str) {
    OLDER
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(HashMap::new)
        .insert(server_id.to_string(), Instant::now());
}

pub(super) fn is_older(server_id: &str) -> bool {
    OLDER
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|older| older.get(server_id))
        .is_some_and(|at| at.elapsed() < OLDER_FOR)
}

/// The computers the user may pick: Settings > Sync's group and the connected computers.
fn choices(state: &AppState) -> Vec<Value> {
    let connected = crate::connected_computers::list();
    let is_connected = |server_id: &str| {
        connected.iter().any(|computer| {
            computer.server_id == server_id && computer.agent_access && computer.waiting.is_none()
        })
    };
    let mut choices: Vec<Value> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let own = &state.metadata.server_id;
    choices.push(json!({
        "serverId": own,
        "name": crate::connected_computers::this_computer_name(),
        "thisComputer": true,
        "connected": true,
    }));
    seen.push(own.clone());
    for computer in group(state).computers {
        if seen.contains(&computer.server_id) {
            continue;
        }
        choices.push(json!({
            "serverId": computer.server_id,
            "name": computer.name,
            "thisComputer": false,
            "connected": is_connected(&computer.server_id),
        }));
        seen.push(computer.server_id);
    }
    for computer in &connected {
        if seen.contains(&computer.server_id) {
            continue;
        }
        choices.push(json!({
            "serverId": computer.server_id,
            "name": computer.name,
            "thisComputer": false,
            "connected": is_connected(&computer.server_id),
        }));
        seen.push(computer.server_id.clone());
    }
    choices
}

/// `connectorsMain` in `/api/readConnectors`: the main computer, how it was picked, whether it
/// answers (`state`: `here`, `there`, `paused`, or `older` when it runs a Ghostex that can't take
/// calls) and the computers to pick from. New and optional: an older desktop never reads it.
pub(super) fn view(state: &AppState, reached: Option<&str>) -> Value {
    let main = main_computer(state);
    let (route_state, message) = if main.this_computer {
        ("here", None)
    } else if is_older(&main.server_id) {
        (
            "older",
            Some(format!(
                "{} runs an older Ghostex that can't hold connectors for your other computers, so this computer uses its own connectors until it is updated.",
                main.name
            )),
        )
    } else {
        match route(state) {
            Route::Paused(message, _) => ("paused", Some(message)),
            _ => match reached {
                Some(failure) => ("paused", Some(failure.to_string())),
                None => ("there", None),
            },
        }
    };
    json!({
        "pick": main.pick,
        "serverId": main.server_id,
        "name": main.name,
        "thisComputer": main.this_computer,
        "state": route_state,
        "message": message,
        "syncMain": group(state).primary.map(|primary| json!({
            "serverId": primary.server_id,
            "name": primary.name,
        })),
        "choices": choices(state),
    })
}

/// `/api/setConnectorsMainComputer` (`pick`: `auto`, `this`, or a computer's server id or name).
pub(crate) fn set_connectors_main_computer(
    state: &AppState,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let pick = params
        .get("pick")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    let saved = match pick {
        "" => {
            return Err(DomainStateError::bad_request(
                "Pick auto, this, or one of your computers.",
            ))
        }
        "auto" | "this" => Saved {
            pick: Some(pick.to_string()),
            name: None,
        },
        named => {
            let found = choices(state).into_iter().find(|choice| {
                choice["serverId"].as_str() == Some(named)
                    || choice["name"]
                        .as_str()
                        .is_some_and(|name| name.eq_ignore_ascii_case(named))
            });
            let Some(found) = found else {
                return Err(DomainStateError::bad_request(
                    "That isn't one of your computers: pick one from Settings > Sync or Settings > Devices.",
                ));
            };
            if found["thisComputer"] == Value::Bool(true) {
                Saved {
                    pick: Some("this".to_string()),
                    name: None,
                }
            } else {
                Saved {
                    pick: found["serverId"].as_str().map(str::to_string),
                    name: found["name"].as_str().map(str::to_string),
                }
            }
        }
    };
    save(&state.paths, &saved).map_err(|error| {
        DomainStateError::corrupt_state(format!("Couldn't save the main computer: {error}"))
    })?;
    if let Some(server_id) = saved.pick.as_deref() {
        OLDER
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert_with(HashMap::new)
            .remove(server_id);
    }
    Ok(json!({ "connectorsMain": view(state, None) }))
}
