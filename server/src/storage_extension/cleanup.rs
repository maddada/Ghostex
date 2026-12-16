//! The Storage page's cleanups: a while after gxserver starts and then daily, each group whose
//! switch is on; Settings' Clean up now (`/api/storageCleanUp`, with `dryRun` for its preview). A
//! run that removed something leaves a quiet "Freed 12 GB on <computer>" notice.
//!
//! CDXC:Storage 2026-12-16 DECISION:
//! User: the cleanup switches (Auto clean worktrees `cleanUpMergedThreads`, `storageClearBuildOutput`, `storageRemoveTestCopies`, `storageClearAgentTemp`) are off by default, run once at start and daily, each only when it is on, work without the scanner, and each run that removed something raises a quiet notice saying what went. Everything a cleanup takes is deleted for good, not moved to the Trash: each is recoverable another way ("i don't like trash cuz it's not saving storage").

use std::sync::Arc;
use std::time::Duration;

use ghostex_gx_protocol::storage_component::{CleanUpReply, CleanUpRequest, RefusedPath};
use tokio::sync::Mutex;

use super::settings;
use super::space::{self, Candidate};
use crate::server::AppState;

/// Let startup work finish first (the storage cleanup sweep waits 3 minutes).
const STARTUP_DELAY: Duration = Duration::from_secs(10 * 60);
const INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

/// One cleanup at a time: the daily run and Clean up now never remove side by side.
fn running() -> &'static Mutex<()> {
    static RUNNING: std::sync::OnceLock<Mutex<()>> = std::sync::OnceLock::new();
    RUNNING.get_or_init(|| Mutex::new(()))
}

/// The groups whose switch is on.
fn switched_on(state: &AppState) -> Vec<String> {
    [
        (space::WORKTREES, settings::AUTO_CLEAN_WORKTREES),
        (space::BUILD_OUTPUT, settings::CLEAR_BUILD_OUTPUT),
        (space::TEST_COPIES, settings::REMOVE_TEST_COPIES),
        (space::AGENT_TEMP, settings::CLEAR_AGENT_TEMP),
    ]
    .into_iter()
    .filter(|(_, key)| settings::switch(state, key))
    .map(|(group, _)| group.to_string())
    .collect()
}

/// Runs the cleanups `request` names (every switched-on one when it names none).
pub(super) async fn clean_up(state: &Arc<AppState>, request: CleanUpRequest) -> CleanUpReply {
    let groups: Vec<String> = if request.groups.is_empty() {
        switched_on(state)
    } else {
        request
            .groups
            .into_iter()
            .filter(|group| space::GROUPS.contains(&group.as_str()))
            .collect()
    };
    if groups.is_empty() {
        return CleanUpReply::default();
    }
    let _running = running().lock().await;
    let collect_state = state.clone();
    let collect_groups = groups.clone();
    let (candidates, sized) = tokio::task::spawn_blocking(move || {
        let mut items: Vec<Candidate> = space::collect(&collect_state, &collect_groups)
            .into_iter()
            .filter(|candidate| candidate.item.removable)
            .collect();
        let sized = space::measure(&collect_state, &mut items);
        (items, sized)
    })
    .await
    .unwrap_or_default();
    if request.dry_run {
        return CleanUpReply {
            freed_bytes: candidates.iter().map(|item| item.item.bytes as i64).sum(),
            items: candidates
                .into_iter()
                .map(|candidate| candidate.item)
                .collect(),
            refused: Vec::new(),
        };
    }
    let by_path: std::collections::HashMap<String, Candidate> = candidates
        .iter()
        .map(|candidate| (candidate.item.path.clone(), candidate.clone()))
        .collect();
    let result = super::remove::remove_candidates(state, candidates, sized).await;
    let items: Vec<_> = result
        .removed
        .iter()
        .filter_map(|removed| {
            by_path
                .get(&removed.path)
                .map(|candidate| candidate.item.clone())
        })
        .collect();
    let refused: Vec<RefusedPath> = result.refused.into_iter().chain(result.failed).collect();
    log_run(state, &items, &refused, result.freed_bytes);
    if !items.is_empty() {
        super::notices::freed(state, &items, result.freed_bytes);
    }
    CleanUpReply {
        items,
        refused,
        freed_bytes: result.freed_bytes,
    }
}

fn log_run(
    state: &AppState,
    items: &[ghostex_gx_protocol::storage_component::SpaceItem],
    refused: &[RefusedPath],
    freed: i64,
) {
    if items.is_empty() && refused.is_empty() {
        return;
    }
    // What a cleanup deleted is always kept in the log, so it can be traced.
    let _ = state.logger.log_record(crate::logging::GxserverLogInput {
        level: crate::logging::LogLevel::Info,
        event: "storageCleanedUp".to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error: None,
        details: Some(serde_json::json!({
            "removed": items.iter().map(|item| &item.path).collect::<Vec<_>>(),
            "refused": refused,
            "freedBytes": freed,
        })),
    });
}

/// The switched-on cleanups a while after start, then daily.
pub(super) fn start_scheduled_cleanups(state: Arc<AppState>) {
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        let mut wait = STARTUP_DELAY;
        loop {
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = tokio::time::sleep(wait) => {}
            }
            wait = INTERVAL;
            let _ = clean_up(&state, CleanUpRequest::default()).await;
        }
    });
}
