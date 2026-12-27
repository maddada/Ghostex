//! The hourly tidying of old records, and closing threads whose item is finished.

use super::*;

pub(super) fn active_pipeline_sweep_due(now: i64) -> bool {
    use std::sync::atomic::{AtomicI64, Ordering};
    static LAST_SWEEP_MS: AtomicI64 = AtomicI64::new(0);
    let interval_ms = (coordinators::unowned_pipeline_wake_ms() / 4).clamp(1_000, 30_000);
    let prev = LAST_SWEEP_MS.load(Ordering::Relaxed);
    if prev != 0 && now.saturating_sub(prev) < interval_ms {
        return false;
    }
    LAST_SWEEP_MS
        .compare_exchange(prev, now, Ordering::Relaxed, Ordering::Relaxed)
        .is_ok()
}

/// Runs coordinator state hygiene once per hour (5m after startup on first pass): archives
/// finished items > 7d, prunes `coordinatorItemOutcome` and stale `sessionReadGrants` > 7d, and
/// persists expired `--until`/`--for-release` memory pruning (Q1130, Q1131).
pub(super) fn coordinator_hygiene_sweep_due(now: i64) -> bool {
    use std::sync::atomic::{AtomicI64, Ordering};
    static LAST_HYGIENE_MS: AtomicI64 = AtomicI64::new(0);
    const HYGIENE_INTERVAL_MS: i64 = 60 * 60 * 1_000;
    let prev = LAST_HYGIENE_MS.load(Ordering::Relaxed);
    if prev != 0 && now.saturating_sub(prev) < HYGIENE_INTERVAL_MS {
        return false;
    }
    LAST_HYGIENE_MS
        .compare_exchange(prev, now, Ordering::Relaxed, Ordering::Relaxed)
        .is_ok()
}

pub(super) fn run_coordinator_hygiene_sweep(db: &rusqlite::Connection) {
    if let Ok(records) = coordinators::list_coordinators(db) {
        for coord in records {
            let key = coord.key();
            let _ = coordinators::prune(db, &key);
            // `read_coordinator` / `list_coordinators` already drops expired `--until` /
            // `--for-release` entries in memory; persist the pruned list if stored JSON still
            // holds expired entries.
            if let Ok(raw_json) = db.query_row(
                "SELECT memoryJson FROM coordinators WHERE projectId = ?1 AND sessionId = ?2",
                rusqlite::params![key.0, key.1],
                |row| row.get::<_, String>(0),
            ) {
                let stored_count = serde_json::from_str::<Value>(&raw_json)
                    .ok()
                    .and_then(|v| v.as_array().map(Vec::len))
                    .unwrap_or(0);
                if stored_count > coord.memory.len() {
                    let _ = coordinators::write_coordinator(db, &coord);
                }
            }
        }
    }
    coordinators::prune_orphaned_item_outcome_rows(db);
    coordinators::prune_stale_read_grants(db, 7);
    let _ = coordinators::prune_thread_rules(db);
    let _ = coordinators::prune_old_resolved_threads(db, 30);
}

/// Heuristic + explicit opt-in guard so long-lived reusable threads (installers, rebuilds, CI
/// watchers, or threads reused across multiple finished items) stay open when an item finishes
/// (Q1131).
pub(super) fn is_reusable_thread(
    title: &str,
    task: &str,
    finished_item_count: usize,
    runtime_settings: Option<&Value>,
) -> bool {
    if runtime_settings
        .and_then(|rt| rt.get("reusableThread"))
        .and_then(Value::as_bool)
        == Some(true)
    {
        return true;
    }
    if finished_item_count >= 2 {
        return true;
    }
    let lower_title = title.to_ascii_lowercase();
    let lower_task = task.to_ascii_lowercase();
    [
        "rebuild",
        "installer",
        "reusable",
        "keep open",
        "keep-open",
        "put test build",
        "brief-mac-rebuild",
    ]
    .iter()
    .any(|kw| lower_title.contains(kw) || lower_task.contains(kw))
}

/// Auto-resolves attached local and remote threads when their last active work item finishes,
/// skipping reusable/pinned threads, active threads, coordinators, and threads with unanswered
/// asks or unshown coming pages (CDXC:Coordinators 2026-12-23 Q1131 `auto-resolve-plus-prune`).
pub(super) fn auto_resolve_finished_item_threads(
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    coord_key: &SessionKey,
    finished_item_ref: &str,
    changed_sessions: &mut Vec<SessionKey>,
) {
    let Ok(all_items) = coordinators::list_work_items(db, coord_key) else {
        return;
    };
    let Some(finished_item) = all_items
        .iter()
        .find(|item| item.reference().eq_ignore_ascii_case(finished_item_ref))
    else {
        return;
    };
    if finished_item.threads.is_empty() {
        return;
    }
    let now = crate::presentation::now_iso();
    for wt in &finished_item.threads {
        let matches_wt = |other: &coordinators::WorkThread| {
            other.server_id == wt.server_id
                && other.project_id == wt.project_id
                && other.session_id == wt.session_id
        };
        let has_other_open_item = all_items.iter().any(|item| {
            !item.reference().eq_ignore_ascii_case(finished_item_ref)
                && item.dropped_at.is_none()
                && item.finished_at.is_none()
                && item.status != "finished"
                && item.threads.iter().any(&matches_wt)
        });
        if has_other_open_item {
            continue;
        }
        let finished_count = all_items
            .iter()
            .filter(|item| {
                item.dropped_at.is_none()
                    && (item.finished_at.is_some() || item.status == "finished")
                    && item.threads.iter().any(&matches_wt)
            })
            .count();

        if wt.server_id.is_empty() {
            let tkey = (wt.project_id.clone(), wt.session_id.clone());
            if tkey == *coord_key {
                continue;
            }
            if coordinators::read_coordinator(db, &tkey.0, &tkey.1)
                .ok()
                .flatten()
                .is_some()
            {
                continue;
            }
            let Ok(Some(thread)) = coordinators::read_thread(db, &tkey.0, &tkey.1) else {
                continue;
            };
            if thread.is_resolved() || thread.coordinator_key() != *coord_key {
                continue;
            }
            let has_open_thread_ask = all_items.iter().any(|item| {
                item.dropped_at.is_none()
                    && item.asks.iter().any(|ask| {
                        ask.is_open()
                            && !ask.withdrawn
                            && ask.from_thread.as_ref().is_some_and(&matches_wt)
                    })
            });
            if has_open_thread_ask
                || coordinators::unshown_page_title_for_thread(db, coord_key, &tkey).is_some()
            {
                continue;
            }
            let session = repository.get_session(&tkey.0, &tkey.1).ok().flatten();
            let title = session
                .as_ref()
                .map(coordinators::session_title_of)
                .unwrap_or_default();
            let runtime = session.as_ref().and_then(|s| s.get("runtimeSettings"));
            if is_reusable_thread(&title, &thread.task, finished_count, runtime) {
                continue;
            }
            let live_state = coordinators::classify_thread_live(
                session.as_ref(),
                ThreadProgress::of(&thread),
                &now,
            );
            let agent_exited = session
                .as_ref()
                .and_then(|s| s.pointer("/runtimeSettings/agentActivity/reason"))
                .and_then(Value::as_str)
                == Some("agentExited");
            if live_state == ThreadState::Working
                || (live_state == ThreadState::Waiting && !agent_exited)
            {
                continue;
            }
            if set_thread_resolved(db, &tkey.0, &tkey.1, true).unwrap_or(false) {
                coordinators::clear_read_grants(db, &tkey.0, &tkey.1);
                if !changed_sessions.contains(&tkey) {
                    changed_sessions.push(tkey);
                }
            }
        } else {
            let rkey = (
                wt.server_id.clone(),
                wt.project_id.clone(),
                wt.session_id.clone(),
            );
            let Ok(Some(remote)) = coordinators::read_remote_thread(db, &rkey) else {
                continue;
            };
            if remote.resolved_at.is_some() || remote.coordinator_key() != *coord_key {
                continue;
            }
            let has_open_thread_ask = all_items.iter().any(|item| {
                item.dropped_at.is_none()
                    && item.asks.iter().any(|ask| {
                        ask.is_open()
                            && !ask.withdrawn
                            && ask.from_thread.as_ref().is_some_and(&matches_wt)
                    })
            });
            if has_open_thread_ask {
                continue;
            }
            if is_reusable_thread(&remote.title, &remote.task, finished_count, None) {
                continue;
            }
            if matches!(remote.last_state.as_deref(), Some("working" | "waiting")) {
                continue;
            }
            let _ = coordinators::set_remote_thread_resolved(db, &rkey, true);
        }
    }
}
