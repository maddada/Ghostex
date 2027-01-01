//! Wakes a coordinator for open items nobody works on.

use super::*;

pub(in crate::server) fn reply_needs_coordinator_attention(
    reply: &str,
    already_opened_holding_ask: bool,
) -> bool {
    let lower = reply.to_ascii_lowercase();
    for line in lower.lines() {
        let trimmed = line.trim();
        let heading_body = trimmed.trim_start_matches('#').trim();
        let is_plain_blocked_heading = heading_body == "blocked"
            || heading_body.starts_with("blocked:")
            || heading_body.starts_with("blocked -");
        if !already_opened_holding_ask
            && (trimmed.starts_with("🛑")
                || trimmed.contains("**blocked")
                || is_plain_blocked_heading)
        {
            return true;
        }
        if trimmed.contains("wake coordinator") || trimmed.contains("needs coordinator") {
            return true;
        }
    }
    false
}

/// Scans idle running v2 coordinators for open Outcome Items with zero active owner (`>= 2m`) or
/// due `--until` waits, returning one-shot wake messages (deduplicated in SQLite metadata).
pub(super) fn collect_active_pipeline_wakes(
    state: &AppState,
    db: &rusqlite::Connection,
    coords: &[coordinators::CoordinatorKeyLifecycle],
    sessions: &mut coordinators::TickSessionCache<'_>,
    now: i64,
) -> Vec<PendingActiveSend> {
    let v2_keys = coordinators::v2_coordinator_keys(db);
    if v2_keys.is_empty() {
        return Vec::new();
    }
    let now_utc = chrono::Utc::now();
    let now_iso_str = crate::presentation::now_iso();
    let open_cloud_runs = crate::cloud_boxes::open_cloud_runs_for_db(db);
    let told_waits = coordinators::words_now(db, now).waits;
    let repository = DomainRepository::new(db, state.metadata.server_id.as_str());
    let mut sends = Vec::new();
    for coord in coords {
        if matches!(coord.lifecycle_state.as_deref(), None | Some("stopped")) {
            continue;
        }
        let coord_key = &coord.key;
        if !v2_keys.contains(coord_key) {
            continue;
        }
        if super::coordinator_compaction::is_holding_reports(coord_key) {
            continue;
        }
        let Some(session) = sessions.get(coord_key) else {
            continue;
        };
        if effective_lifecycle_state(&session) != "running" {
            continue;
        }
        if crate::accounts::reset_used::waits_at_usage_limit(state, &session) {
            continue;
        }
        // Only sweep idle coordinators (skip while actively working on a turn).
        let activity = session
            .pointer("/runtimeSettings/agentActivity/activity")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if activity == "working" {
            continue;
        }
        let Ok(items) = coordinators::list_work_items(db, coord_key) else {
            continue;
        };
        if items.is_empty() {
            continue;
        }
        let mut active_local: HashSet<SessionKey> = HashSet::new();
        if let Ok(threads) = coordinators::list_threads_for(db, &coord_key.0, &coord_key.1) {
            for th in threads {
                let th_key = th.key();
                if th.is_resolved() || &th_key == coord_key {
                    continue;
                }
                let th_sess = sessions.get(&th_key);
                let st = coordinators::classify_thread_live(
                    th_sess.as_deref(),
                    coordinators::ThreadProgress::of(&th),
                    &now_iso_str,
                );
                if matches!(
                    st,
                    coordinators::ThreadState::Working | coordinators::ThreadState::Waiting
                ) || coordinators::task_wait::detail(&th.project_id, &th.session_id).is_some()
                    // At rest, and it said what it waits for: the wait its row shows (panel.rs).
                    || (matches!(
                        st,
                        coordinators::ThreadState::Finished | coordinators::ThreadState::Sleeping
                    ) && told_waits.contains_key(&th_key))
                    || crate::claude_cloud::waits_on_cloud_subworkers(db, &repository, &th_key)
                    || (!open_cloud_runs.is_empty()
                        && th_sess.as_deref().is_some_and(|sess| {
                            let path = crate::worktree_sessions::read_worktree_session_marker(sess)
                                .map(|m| m.path)
                                .or_else(|| {
                                    sess.get("cwd").and_then(Value::as_str).map(str::to_string)
                                })
                                .unwrap_or_default();
                            let norm = path.trim().trim_end_matches('/');
                            !norm.is_empty()
                                && open_cloud_runs
                                    .iter()
                                    .any(|r| r.worktree.trim().trim_end_matches('/') == norm)
                        }))
                {
                    active_local.insert(th_key);
                }
            }
        }
        let mut active_remote: HashSet<(String, String, String)> = HashSet::new();
        if let Ok(rthreads) = coordinators::list_remote_threads_for(db, coord_key) {
            for rt in rthreads {
                if rt.resolved_at.is_none()
                    && rt.last_state.as_deref().is_some_and(|s| {
                        s == coordinators::ThreadState::Working.as_str()
                            || s == coordinators::ThreadState::Waiting.as_str()
                    })
                {
                    active_remote.insert(rt.key());
                }
            }
        }
        let alerts = coordinators::find_unowned_pipeline_alerts(
            &state.paths.root_dir,
            db,
            coord_key,
            &items,
            &active_local,
            &active_remote,
            now,
        );
        if !alerts.is_empty() {
            let lines: Vec<String> = alerts
                .iter()
                .map(|a| {
                    let target_part = if a.target.is_empty() {
                        String::new()
                    } else {
                        format!(" [target: {}]", a.target)
                    };
                    format!(
                        "- {} (\"{}\"){} : {}",
                        a.item_ref, a.title, target_part, a.reason
                    )
                })
                .collect();
            let sig = alerts
                .iter()
                .map(|a| a.signature.as_str())
                .collect::<Vec<_>>()
                .join("|");
            let unowned_rules = coordinators::standing_rules::matching_wakeup_block(
                db,
                coord_key,
                coordinators::RuleTrigger::WhenUnowned,
                None,
                None,
                None,
            );
            let mut msg = format!(
                "Ghostex active pipeline check: open item(s) have no active owner:\n{}\nAssign the next thread (prioritizing any requested target first), close the item, or park/wait it explicitly.",
                lines.join("\n")
            );
            if let Some(block) = unowned_rules {
                msg.push_str("\n\n");
                msg.push_str(&block);
            }
            sends.push(PendingActiveSend {
                target: coord_key.clone(),
                remote_server_id: None,
                message: msg,
                request_id: format!("pipeline-unowned:{}:{}", coord_key.1, sig),
                scope_sync: None,
            });
        }
        let due = coordinators::find_due_date_wait_alerts(db, coord_key, &items, now_utc);
        if !due.is_empty() {
            let lines: Vec<String> = due
                .iter()
                .map(|(r, t, until)| format!("- {r} (\"{t}\") due {until}"))
                .collect();
            let sig = due
                .iter()
                .map(|(r, _, u)| format!("{r}:{u}"))
                .collect::<Vec<_>>()
                .join("|");
            sends.push(PendingActiveSend {
                target: coord_key.clone(),
                remote_server_id: None,
                message: format!(
                    "Ghostex active pipeline check: scheduled wait(s) are now due:\n{}\nResume, finish, or reschedule each item.",
                    lines.join("\n")
                ),
                request_id: format!("pipeline-due:{}:{}", coord_key.1, sig),
                scope_sync: None,
            });
        }
    }
    sends
}
