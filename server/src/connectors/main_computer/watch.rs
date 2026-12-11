//! While another computer holds this computer's connectors, asks it every half minute whether
//! its connectors changed, so this computer's agents list their tools again and Settings reads
//! again; and tells Settings when the main computer goes away or comes back.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use crate::server::AppState;

use super::link;
use super::pick::{self, Route};

const EVERY: Duration = Duration::from_secs(30);
const STATUS_TIMEOUT: Duration = Duration::from_secs(10);

/// What the last look found: the main computer and its revision, or that it wasn't reached.
#[derive(Clone, PartialEq)]
enum Seen {
    Nothing,
    Reached(String, u64),
    Away(String),
}

fn look(state: &AppState) -> Seen {
    if !super::super::connectors_enabled(&state.paths) {
        return Seen::Nothing;
    }
    match pick::route(state) {
        Route::Here => Seen::Nothing,
        Route::Paused(_, main) => Seen::Away(main.server_id),
        Route::There(computer, main) => {
            match link::call(&computer, "status", json!({}), STATUS_TIMEOUT) {
                Ok(answer) => Seen::Reached(
                    main.server_id,
                    answer.get("revision").and_then(Value::as_u64).unwrap_or(0),
                ),
                Err(link::Failed::Older) => Seen::Nothing,
                Err(_) => Seen::Away(main.server_id),
            }
        }
    }
}

pub(crate) fn start_main_computer_watch(state: Arc<AppState>) {
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        let mut seen = Seen::Nothing;
        loop {
            tokio::select! {
                _ = tokio::time::sleep(EVERY) => {}
                _ = shutdown.recv() => return,
            }
            let task_state = state.clone();
            let Ok(now) = tokio::task::spawn_blocking(move || look(&task_state)).await else {
                continue;
            };
            if now != seen {
                // The first look after start, or a change there or in reaching it.
                if seen != Seen::Nothing || now != Seen::Nothing {
                    super::super::broadcast_connectors_changed(
                        &state,
                        crate::workspaces::DEFAULT_WORKSPACE_ID,
                    );
                }
                seen = now;
            }
        }
    });
}
