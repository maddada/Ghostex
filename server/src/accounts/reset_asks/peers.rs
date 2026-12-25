//! One question per reset, not one per computer: each computer tells the user's other ones what it
//! asked and what was answered.
//!
//! CDXC:AgentProviders 2026-12-24 WHY:
//! A computer never uses a reset because another one says the user agreed: it only stays quiet, and leaves the reset alone when the answer there was to let it expire. The computer that got the yes uses the reset, so a Claude grant that holds several is not spent once per computer.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::record::{self, Answer};
use crate::server::AppState;

pub(crate) const READ_ENDPOINT: &str = "/api/readResetAsks";
/// A computer that does not answer in this long is left out of this pass.
const ANSWER_WITHIN: Duration = Duration::from_secs(5);
/// Remember peers running an older Ghostex (404 / unsupported) for this long (or until they
/// disconnect, reconnect, or recover) so periodic polls do not repeat 404s.
const OLDER_PEER_CACHE_TTL: Duration = Duration::from_secs(30 * 60);

fn older_peers() -> MutexGuard<'static, HashMap<String, (Instant, u64)>> {
    static OLDER: OnceLock<Mutex<HashMap<String, (Instant, u64)>>> = OnceLock::new();
    OLDER
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Whether an error says the other gxserver does not know `READ_ENDPOINT` (matching
/// `free_computers::peers::is_older`).
fn is_older(error: &str) -> bool {
    error.contains(READ_ENDPOINT)
        && (error.contains("can't use") || error.contains("No gxserver endpoint"))
        || error.contains("isn't available over a computer pair")
        || crate::connected_computers::asks_for_update(error)
}

/// A question another computer asked.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::accounts) struct PeerAsk {
    #[serde(default)]
    pub(super) server_id: String,
    /// `reset_key` of each reset it is about.
    pub(super) keys: Vec<String>,
    #[serde(default)]
    pub(super) answer: Option<Answer>,
    #[serde(default)]
    pub(super) answered_at: Option<String>,
}

/// `/api/readResetAsks`: this computer's questions, by the resets' keys. It changes nothing.
pub(crate) fn read_endpoint_value(state: &AppState) -> Value {
    let asks: Vec<PeerAsk> = crate::storage::open_gxserver_database(&state.paths)
        .map(|db| record::read(&db).asks)
        .unwrap_or_default()
        .into_iter()
        .map(|ask| PeerAsk {
            server_id: String::new(),
            keys: ask.resets.into_iter().map(|reset| reset.key).collect(),
            answer: ask.answer,
            answered_at: ask.answered_at,
        })
        .collect();
    json!({ "asks": asks })
}

async fn read_one(state: Arc<AppState>, server_id: String) -> Vec<PeerAsk> {
    let path = format!(
        "{}{READ_ENDPOINT}",
        crate::connected_computers::relay_base_url("", &server_id),
    );
    let call = crate::server::internal_rpc(&state, &path, json!({}));
    let answer = match tokio::time::timeout(ANSWER_WITHIN, call).await {
        Ok(Ok(answer)) => {
            older_peers().remove(&server_id);
            answer
        }
        Ok(Err(error)) if is_older(&error) => {
            let epoch = crate::connected_computers::reachability::recovery_epoch(&server_id);
            older_peers().insert(server_id, (Instant::now(), epoch));
            return Vec::new();
        }
        _ => return Vec::new(),
    };
    answer["asks"]
        .as_array()
        .into_iter()
        .flatten()
        // An answer a newer Ghostex knows and this one doesn't leaves that question out.
        .filter_map(|ask| serde_json::from_value::<PeerAsk>(ask.clone()).ok())
        .map(|ask| PeerAsk {
            server_id: server_id.clone(),
            ..ask
        })
        .collect()
}

/// What every connected computer asked. One that is away, off or older says nothing.
pub(in crate::accounts) async fn read_peers(state: &Arc<AppState>) -> Vec<PeerAsk> {
    let computers = crate::connected_computers::list();
    let current_epochs: HashMap<&str, u64> = computers
        .iter()
        .map(|computer| {
            (
                computer.server_id.as_str(),
                crate::connected_computers::reachability::recovery_epoch(&computer.server_id),
            )
        })
        .collect();
    let now = Instant::now();
    let skip_older: HashSet<String> = {
        let mut older = older_peers();
        older.retain(|server_id, (cached_at, cached_epoch)| {
            now.saturating_duration_since(*cached_at) < OLDER_PEER_CACHE_TTL
                && current_epochs.get(server_id.as_str()) == Some(cached_epoch)
        });
        older.keys().cloned().collect()
    };
    let mut reads = tokio::task::JoinSet::new();
    for computer in computers {
        if computer.server_id != state.metadata.server_id
            && computer.agent_access
            && computer.waiting_message().is_none()
            && !crate::connected_computers::relay_in_cooldown(&computer.server_id, READ_ENDPOINT)
            && !skip_older.contains(&computer.server_id)
        {
            reads.spawn(read_one(state.clone(), computer.server_id));
        }
    }
    let mut asks = Vec::new();
    while let Some(read) = reads.join_next().await {
        asks.extend(read.unwrap_or_default());
    }
    asks
}
