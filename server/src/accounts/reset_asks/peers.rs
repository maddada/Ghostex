//! One question per reset, not one per computer: each computer tells the user's other ones what it
//! asked and what was answered.
//!
//! CDXC:AgentProviders 2026-12-24 WHY:
//! A computer never uses a reset because another one says the user agreed: it only stays quiet, and leaves the reset alone when the answer there was to let it expire. The computer that got the yes uses the reset, so a Claude grant that holds several is not spent once per computer.

use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::record::{self, Answer};
use crate::server::AppState;

pub(crate) const READ_ENDPOINT: &str = "/api/readResetAsks";
/// A computer that does not answer in this long is left out of this pass.
const ANSWER_WITHIN: Duration = Duration::from_secs(5);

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
    let Ok(Ok(answer)) = tokio::time::timeout(ANSWER_WITHIN, call).await else {
        return Vec::new();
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
    let mut reads = tokio::task::JoinSet::new();
    for computer in crate::connected_computers::list() {
        if computer.server_id != state.metadata.server_id
            && computer.agent_access
            && computer.waiting_message().is_none()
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
