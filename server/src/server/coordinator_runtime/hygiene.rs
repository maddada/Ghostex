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

pub(super) fn run_coordinator_hygiene_sweep(
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
) -> Vec<SessionKey> {
    let now_utc = chrono::Utc::now();
    let now_iso = crate::presentation::now_iso();
    let open_cloud_runs = crate::cloud_boxes::open_cloud_runs_for_db(db);
    let mut changed_sessions = Vec::new();
    let Ok(on_their_way) = crate::coordinator_move::on_their_way(db) else {
        return changed_sessions;
    };
    if let Ok(records) = coordinators::list_coordinators(db) {
        for coord in records {
            let key = coord.key();
            if on_their_way.contains(&key) {
                continue;
            }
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
            sweep_finished_sleeping_threads(
                db,
                repository,
                &key,
                &now_iso,
                now_utc,
                &open_cloud_runs,
                &mut changed_sessions,
            );
        }
    }
    coordinators::keep_words_of(db, || {
        let here = coordinators::list_open_threads(db).ok()?;
        let elsewhere = coordinators::list_remote_threads(db).ok()?;
        let open = here.iter().map(ThreadRecord::key).chain(
            elsewhere
                .iter()
                .filter(|thread| thread.resolved_at.is_none())
                .map(|thread| coordinators::remote_words_key(&thread.key())),
        );
        Some(open.collect())
    });
    coordinators::prune_stale_read_grants(db, 7);
    changed_sessions
}

/// Resolves stale sleeping/closed threads whose attached items are all finished/dropped (idle
/// >= 2h) or that reported >= 24h ago with no attached open items, skipping reusable threads,
/// coordinators, open asks, unshown pages, active `task_wait` or a wait it told, and in-flight cloud runs
/// (CDXC:Coordinators 2026-12-27 WK-4).
fn sweep_finished_sleeping_threads(
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    coord_key: &SessionKey,
    now_iso: &str,
    now_utc: chrono::DateTime<chrono::Utc>,
    open_cloud_runs: &[crate::cloud_boxes::OpenCloudRun],
    changed_sessions: &mut Vec<SessionKey>,
) {
    let all_items = coordinators::list_work_items(db, coord_key).unwrap_or_default();
    let parse_ts = |s: &str| {
        chrono::DateTime::parse_from_rfc3339(s)
            .ok()
            .map(|dt| dt.with_timezone(&chrono::Utc))
    };

    if let Ok(open_local) = coordinators::list_open_threads_for(db, &coord_key.0, &coord_key.1) {
        for thread in open_local {
            let tkey = thread.key();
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
            if coordinators::task_wait::detail(&tkey.0, &tkey.1).is_some() {
                continue;
            }
            if coordinators::standing_wait(db, &tkey, now_utc.timestamp_millis()).is_some() {
                continue;
            }
            let matches_local = |wt: &coordinators::WorkThread| {
                wt.server_id.is_empty() && wt.project_id == tkey.0 && wt.session_id == tkey.1
            };
            let has_open_item = all_items.iter().any(|item| {
                item.dropped_at.is_none()
                    && item.finished_at.is_none()
                    && item.status != "finished"
                    && item.threads.iter().any(&matches_local)
            });
            if has_open_item {
                continue;
            }
            let has_open_ask = all_items.iter().any(|item| {
                item.dropped_at.is_none()
                    && item.asks.iter().any(|ask| {
                        ask.is_open()
                            && !ask.withdrawn
                            && ask.from_thread.as_ref().is_some_and(&matches_local)
                    })
            });
            if has_open_ask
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
            if is_reusable_thread(&title, &thread.task, 0, runtime) {
                continue;
            }
            if !open_cloud_runs.is_empty() {
                let path = session
                    .as_ref()
                    .and_then(|s| {
                        crate::worktree_sessions::read_worktree_session_marker(s)
                            .map(|m| m.path)
                            .or_else(|| s.get("cwd").and_then(Value::as_str).map(str::to_string))
                    })
                    .unwrap_or_default();
                let norm = path.trim().trim_end_matches('/');
                if !norm.is_empty()
                    && open_cloud_runs
                        .iter()
                        .any(|r| r.worktree.trim().trim_end_matches('/') == norm)
                {
                    continue;
                }
            }
            // Its cloud subworkers' news is still to come.
            if crate::claude_cloud::waits_on_cloud_subworkers(db, repository, &tkey) {
                continue;
            }
            let live_state = coordinators::classify_thread_live(
                session.as_ref(),
                ThreadProgress::of(&thread),
                now_iso,
            );
            let agent_exited = session
                .as_ref()
                .and_then(|s| s.pointer("/runtimeSettings/agentActivity/reason"))
                .and_then(Value::as_str)
                == Some("agentExited");
            let eligible_state = matches!(
                live_state,
                ThreadState::Sleeping | ThreadState::Closed | ThreadState::Done
            ) || (live_state == ThreadState::Waiting && agent_exited);
            if !eligible_state {
                continue;
            }
            let last_at = [
                thread.reported_at.as_deref(),
                Some(thread.updated_at.as_str()),
                Some(thread.created_at.as_str()),
            ]
            .into_iter()
            .flatten()
            .filter_map(parse_ts)
            .max();
            let Some(last_at) = last_at else {
                continue;
            };
            let idle = now_utc.signed_duration_since(last_at);
            let has_finished_item = all_items.iter().any(|item| {
                item.dropped_at.is_none()
                    && (item.finished_at.is_some() || item.status == "finished")
                    && item.threads.iter().any(&matches_local)
            });
            let due = ((has_finished_item || live_state == ThreadState::Closed || agent_exited)
                && idle >= chrono::Duration::hours(2))
                || (thread.reported_at.is_some() && idle >= chrono::Duration::hours(24));
            if !due {
                continue;
            }
            if set_thread_resolved(db, &tkey.0, &tkey.1, true).unwrap_or(false) {
                coordinators::clear_read_grants(db, &tkey.0, &tkey.1);
                if !changed_sessions.contains(&tkey) {
                    changed_sessions.push(tkey);
                }
            }
        }
    }

    if let Ok(remotes) = coordinators::list_remote_threads_for(db, coord_key) {
        for remote in remotes {
            if remote.resolved_at.is_some() {
                continue;
            }
            let rkey = remote.key();
            if is_reusable_thread(&remote.title, &remote.task, 0, None) {
                continue;
            }
            if matches!(
                remote.last_state.as_deref(),
                Some("working" | "waiting" | "finished")
            ) {
                continue;
            }
            let matches_remote = |wt: &coordinators::WorkThread| {
                wt.server_id == rkey.0 && wt.project_id == rkey.1 && wt.session_id == rkey.2
            };
            let has_open_item = all_items.iter().any(|item| {
                item.dropped_at.is_none()
                    && item.finished_at.is_none()
                    && item.status != "finished"
                    && item.threads.iter().any(&matches_remote)
            });
            let has_open_ask = all_items.iter().any(|item| {
                item.dropped_at.is_none()
                    && item.asks.iter().any(|ask| {
                        ask.is_open()
                            && !ask.withdrawn
                            && ask.from_thread.as_ref().is_some_and(&matches_remote)
                    })
            });
            if has_open_item || has_open_ask {
                continue;
            }
            let last_at = [
                remote.reported_at.as_deref(),
                Some(remote.updated_at.as_str()),
            ]
            .into_iter()
            .flatten()
            .filter_map(parse_ts)
            .max();
            let Some(last_at) = last_at else {
                continue;
            };
            let idle = now_utc.signed_duration_since(last_at);
            let has_finished_item = all_items.iter().any(|item| {
                item.dropped_at.is_none()
                    && (item.finished_at.is_some() || item.status == "finished")
                    && item.threads.iter().any(&matches_remote)
            });
            let due = ((has_finished_item || remote.last_state.as_deref() == Some("closed"))
                && idle >= chrono::Duration::hours(2))
                || (remote.reported_at.is_some() && idle >= chrono::Duration::hours(24));
            if due {
                let _ = coordinators::set_remote_thread_resolved(db, &rkey, true);
            }
        }
    }
}

/// Explicit opt-in guard so reusable threads stay open when an item finishes (CDXC:Coordinators
/// 2026-12-27 WK-4: relies on `runtimeSettings.reusableThread == true` or explicit title opt-in
/// matching `finished_worker_backlog::says_keep`, never brief substring guesses or finished item
/// count).
pub(super) fn is_reusable_thread(
    title: &str,
    _task: &str,
    _finished_item_count: usize,
    runtime_settings: Option<&Value>,
) -> bool {
    if runtime_settings
        .and_then(|rt| rt.get("reusableThread"))
        .and_then(Value::as_bool)
        == Some(true)
    {
        return true;
    }
    let lower_title = title.to_ascii_lowercase();
    ["reusable", "keep open", "keep-open"]
        .iter()
        .any(|kw| lower_title.contains(kw))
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

#[cfg(test)]
#[test]
fn hourly_cleanup_keeps_an_ordinary_chats_open_item_notes() {
    let mut db = rusqlite::Connection::open_in_memory().unwrap();
    crate::storage::run_gxserver_migrations(&mut db).unwrap();
    let key = ("P1".to_string(), "Gchat".to_string());
    let item = coordinators::WorkItem {
        number: 1,
        title: "Open work".to_string(),
        status: "moving".to_string(),
        created_at: "2026-01-01T00:00:00.000Z".to_string(),
        updated_at: "2026-01-01T00:00:00.000Z".to_string(),
        ..Default::default()
    };
    coordinators::write_work_item(&db, &key, &item).unwrap();
    coordinators::upsert_item_outcome(&db, &key, 1, None, Some("phone"), Some("tested"));
    run_coordinator_hygiene_sweep(&db, &DomainRepository::new(&db, "S1"));
    assert_eq!(
        coordinators::read_item_outcome(&db, &key, 1).done_when,
        "tested"
    );
}
