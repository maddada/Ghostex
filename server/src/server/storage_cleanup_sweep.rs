//! The storage cleanup sweep: a few minutes after gxserver starts and then once a day, it applies
//! every age limit in `crate::storage_cleanup` and its owners' (Codex mirror, visual pages), on
//! every platform and on remote computers alike, and logs one line saying what it deleted.
//!
//! CDXC:ServerDaemon 2026-11-03 DECISION:
//! User: Ghostex's data folders had reached 5.4 GB with nothing ever deleted. The age limits are a gxserver feature for every user ("gxserver feature for everyone"), applied silently ("None, just do it quietly"; no Settings page, settings or CLI verb) and from the first run ("Nothing, just run it"; no notice or prompt). The limits themselves sit beside each rule.
//!
//! SEE-ALSO: server/src/storage_cleanup/, server/src/codex_rollout_archive.rs (`prune_unread_mirrors`), server/src/visual_pages/store.rs (`prune_old_pages`).

use super::*;

use crate::storage_cleanup::{expired_closed_sessions, CLOSED_SESSION_MAX_IDLE};

/// Let startup work (wake-on-open, transcript scans, clients reconnecting) finish first.
const STARTUP_DELAY: Duration = Duration::from_secs(3 * 60);
const SWEEP_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
/// Closed sessions removed in one sweep; a backlog bigger than this finishes on later days.
const MAX_SESSIONS_PER_SWEEP: usize = 5_000;
/// The pause between two session removals, so the presentation deltas they broadcast reach
/// clients as a trickle rather than a burst.
const SESSION_REMOVAL_PACING: Duration = Duration::from_millis(20);

pub(crate) fn start_storage_cleanup_sweep(state: Arc<AppState>) {
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        let mut wait = STARTUP_DELAY;
        loop {
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = tokio::time::sleep(wait) => {}
            }
            wait = SWEEP_INTERVAL;
            let sweep_state = state.clone();
            let _ = tokio::task::spawn_blocking(move || run_sweep(&sweep_state)).await;
        }
    });
}

fn run_sweep(state: &AppState) {
    let now = std::time::SystemTime::now();
    let paths = &state.paths;
    let mut gone_pages = Vec::new();
    let files = [
        (
            "images",
            crate::storage_cleanup::prune_images(&paths.app_data_dir, now),
        ),
        (
            "codexMirror",
            crate::codex_rollout_archive::prune_unread_mirrors(now),
        ),
        (
            "visualPages",
            crate::visual_pages::prune_old_pages(&paths.root_dir, now, &mut gone_pages),
        ),
        (
            "logs",
            crate::storage_cleanup::prune_logs(&paths.logs_dir, now),
        ),
        ("zmxLogs", crate::storage_cleanup::prune_zmx_logs(now)),
        (
            "backups",
            crate::storage_cleanup::prune_backups(&paths.root_dir, &paths.app_state_dir, now),
        ),
        (
            "acpSpool",
            crate::acp::host::prune_acp_spool(&paths.root_dir, now),
        ),
        (
            "visualChecks",
            crate::storage_cleanup::prune_visual_checks(now),
        ),
        (
            "chatMirrors",
            crate::storage_cleanup::prune_chat_mirrors(&paths.root_dir, now),
        ),
        (
            "antigravityMirrorGzip",
            crate::session_chat_antigravity_mirror::compress_inactive_mirrors(&paths.root_dir, now),
        ),
        (
            "dictations",
            crate::voice_agent::prune_old_dictations(paths, now),
        ),
        (
            "commandActions",
            crate::storage_cleanup::prune_command_actions(&paths.app_state_dir, now),
        ),
        (
            "connectorAnswers",
            crate::storage_cleanup::prune_connector_answers(&paths.app_data_dir, now),
        ),
    ];
    settle_gone_pages(state, gone_pages);
    let _ = crate::logging::prune_gxserver_log_lines(paths, crate::logging::LOG_FILE_MAX_LINES);
    crate::zmx::remove_unused_session_hosts();
    let worktree_prune = open_gxserver_database(paths)
        .map(|db| crate::storage_cleanup::prune_git_worktrees(&db))
        .unwrap_or_default();
    let sessions = remove_expired_closed_sessions(state);
    let legacy_scan_cache_rows = open_gxserver_database(paths)
        .map(|db| {
            crate::external_sessions::migrate_and_clear_legacy_state_db_scan_cache(
                &paths.app_cache_dir,
                &db,
            )
        })
        .unwrap_or(0);
    let packages =
        crate::storage_cleanup::prune_server_packages(&paths.app_data_dir.join("gxserver"), now);
    let mut total = packages.tally;
    let mut details = Map::new();
    if !packages.names.is_empty() {
        details.insert(
            "serverPackages".to_string(),
            json!({
                "removed": packages.names,
                "files": packages.tally.files,
                "bytes": packages.tally.bytes,
                "stillInUse": packages.in_use,
            }),
        );
    }
    for (name, tally) in files {
        total.add(tally);
        if tally.files > 0 {
            details.insert(
                name.to_string(),
                json!({ "files": tally.files, "bytes": tally.bytes }),
            );
        }
    }
    if worktree_prune.pruned_entries > 0 {
        details.insert(
            "worktreePrune".to_string(),
            json!({
                "repos": worktree_prune.repos,
                "prunedEntries": worktree_prune.pruned_entries,
            }),
        );
    }
    if legacy_scan_cache_rows > 0 {
        details.insert(
            "legacyScanCacheRows".to_string(),
            json!(legacy_scan_cache_rows),
        );
    }
    if details.is_empty() && total.files == 0 && sessions == 0 && worktree_prune.pruned_entries == 0
    {
        return;
    }
    details.insert("files".to_string(), json!(total.files));
    details.insert("bytes".to_string(), json!(total.bytes));
    details.insert("closedSessions".to_string(), json!(sessions));
    // Deleting the user's files is rare (daily, and only past an age limit) and must be traceable,
    // so the summary is persisted without a diagnostic area, like the empty-session closes.
    let _ = state.logger.log(GxserverLogInput {
        level: LogLevel::Warn,
        event: "storageCleanup".to_string(),
        server_id: Some(state.metadata.server_id.clone()),
        request_id: None,
        client: None,
        duration_ms: None,
        error: None,
        details: Some(Value::Object(details)),
    });
}

/// Settles the cards of the deleted pages `gone`, and once those of pages deleted before a deleted
/// page left a note (visual_pages/gone.rs), also in chats that no longer run and so are never read
/// again on their own.
pub(super) fn settle_gone_pages(state: &AppState, mut gone: Vec<String>) {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return;
    };
    let root = &state.paths.root_dir;
    gone.extend(crate::visual_pages::note_earlier_gone_pages(&db, root).unwrap_or_default());
    for (project_id, session_id) in
        crate::session_chat_resources::settle_gone_pages(&db, root, &gone)
    {
        crate::session_chat_open_questions::refresh(state, &project_id, &session_id, None);
        crate::session_chat_resources::announce(state, &db, &project_id, &session_id);
    }
}

/// Removes the closed sessions past [`CLOSED_SESSION_MAX_IDLE`] and returns how many went.
fn remove_expired_closed_sessions(state: &AppState) -> usize {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return 0;
    };
    let cutoff = chrono::Utc::now()
        - chrono::Duration::from_std(CLOSED_SESSION_MAX_IDLE).unwrap_or_default();
    let cutoff = cutoff.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let Ok(expired) = expired_closed_sessions(&db, &cutoff, MAX_SESSIONS_PER_SWEEP) else {
        return 0;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let mut removed = 0;
    for (project_id, session_id) in expired {
        // Deleted by the user: it goes on its own once its Undo is over (crate::session_delete).
        if crate::session_delete::is_deleted(&project_id, &session_id) {
            continue;
        }
        let mut params = Map::new();
        params.insert("projectId".into(), json!(project_id));
        params.insert("sessionId".into(), json!(session_id));
        params.insert("reason".into(), json!("storageCleanup"));
        if remove_session_row(state, &db, &repository, &params).is_ok() {
            removed += 1;
        }
        std::thread::sleep(SESSION_REMOVAL_PACING);
    }
    removed
}
