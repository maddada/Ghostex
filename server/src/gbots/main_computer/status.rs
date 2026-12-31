//! Which computer is the main one, and how many GBots each of the user's computers holds.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::server::AppState;
use crate::settings_sync::{GroupComputer, GroupView};

/// The main computer as GBots see it.
#[derive(Clone, Debug)]
pub(crate) struct MainComputer {
    pub(crate) server_id: String,
    pub(crate) name: String,
    pub(crate) this_computer: bool,
    /// No pick: this is the user's only computer, so it is the main one.
    pub(crate) implicit: bool,
}

const GROUP_FRESH: Duration = Duration::from_secs(5);
const PEERS_FRESH: Duration = Duration::from_secs(20);

static GROUP: Mutex<Option<(Instant, GroupView)>> = Mutex::new(None);

/// The sync group, read at most every few seconds (the stored row can be a few megabytes).
pub(crate) fn group(state: &AppState) -> GroupView {
    let mut cached = GROUP.lock().unwrap_or_else(|poison| poison.into_inner());
    // Tests run several computers in one process.
    let of_this_computer = |view: &GroupView| {
        view.computers.iter().any(|computer| {
            computer.this_computer && computer.server_id == state.metadata.server_id
        })
    };
    if let Some((at, view)) = cached.as_ref() {
        if at.elapsed() < GROUP_FRESH && of_this_computer(view) {
            return view.clone();
        }
    }
    let view = crate::settings_sync::group_view(state).unwrap_or_else(|_| GroupView {
        primary: None,
        computers: vec![GroupComputer {
            server_id: state.metadata.server_id.clone(),
            name: crate::connected_computers::this_computer_name(),
            this_computer: true,
        }],
    });
    *cached = Some((Instant::now(), view.clone()));
    view
}

/// Forgets the cached group, after this computer changed the pick.
pub(crate) fn forget_group() {
    *GROUP.lock().unwrap_or_else(|poison| poison.into_inner()) = None;
}

/// The main computer: the primary picked in Settings > Sync, else this computer when it is the
/// user's only one; `None` while several computers wait for a pick.
pub(crate) fn main_computer(state: &AppState) -> Option<MainComputer> {
    let view = group(state);
    let this_id = &state.metadata.server_id;
    if let Some(primary) = view.primary {
        return Some(MainComputer {
            this_computer: &primary.server_id == this_id,
            server_id: primary.server_id,
            name: primary.name,
            implicit: false,
        });
    }
    (view.computers.len() <= 1).then(|| MainComputer {
        server_id: this_id.clone(),
        name: crate::connected_computers::this_computer_name(),
        this_computer: true,
        implicit: true,
    })
}

/// What another computer last said about its GBots.
#[derive(Clone, Debug, Default)]
pub(crate) struct PeerGbots {
    pub(crate) bots: usize,
    pub(crate) names: Vec<String>,
    /// The move that computer runs as the main computer, as its `count` answered it.
    pub(crate) job: Option<Value>,
    /// Its last finished move, while the user hasn't closed its card.
    pub(crate) done: Option<Value>,
}

static PEERS: Mutex<BTreeMap<String, PeerGbots>> = Mutex::new(BTreeMap::new());
static PEERS_AT: Mutex<Option<Instant>> = Mutex::new(None);
static REFRESHING: AtomicBool = AtomicBool::new(false);

/// What the user's other connected computers last said; asks them again in the background when
/// that is older than a few seconds, so a status call never waits on another computer.
pub(crate) fn peers(state: &AppState) -> BTreeMap<String, PeerGbots> {
    let stale = PEERS_AT
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .is_none_or(|at| at.elapsed() >= PEERS_FRESH);
    if stale && !REFRESHING.swap(true, Ordering::SeqCst) {
        match super::super::computer::app_state() {
            Some(state) => {
                std::thread::spawn(move || {
                    refresh_peers(&state);
                    REFRESHING.store(false, Ordering::SeqCst);
                });
            }
            None => {
                refresh_peers(state);
                REFRESHING.store(false, Ordering::SeqCst);
            }
        }
    }
    PEERS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .clone()
}

/// Asks the connected computers again now (after a pick or a move changed what they hold).
pub(crate) fn refresh_soon() {
    *PEERS_AT.lock().unwrap_or_else(|poison| poison.into_inner()) = None;
}

fn refresh_peers(state: &AppState) {
    let group = group(state);
    let mut found = BTreeMap::new();
    for computer in group
        .computers
        .iter()
        .filter(|computer| !computer.this_computer)
    {
        let Some(peer) =
            crate::connected_computers::find(&computer.server_id).filter(|peer| peer.agent_access)
        else {
            continue;
        };
        let Ok(answer) = super::super::computer::call_computer(
            &peer,
            super::super::GBOTS_REMOTE_ENDPOINT,
            json!({ "main": { "op": "count" } }),
        ) else {
            continue;
        };
        found.insert(
            computer.server_id.clone(),
            PeerGbots {
                bots: answer["bots"].as_u64().unwrap_or_default() as usize,
                names: answer["names"]
                    .as_array()
                    .map(|names| {
                        names
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default(),
                job: answer.get("move").filter(|job| !job.is_null()).cloned(),
                done: answer.get("done").filter(|job| !job.is_null()).cloned(),
            },
        );
    }
    *PEERS.lock().unwrap_or_else(|poison| poison.into_inner()) = found;
    *PEERS_AT.lock().unwrap_or_else(|poison| poison.into_inner()) = Some(Instant::now());
}
