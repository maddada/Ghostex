//! `/api/*Coordinator*` endpoints: read, list, update, link and resolve.

use chrono::Utc;
use rusqlite::Connection;
use serde_json::{json, Map, Value};

use super::records::STARTED_BY_COORDINATOR_KEY;
use super::records::{
    acknowledge_thread_pending_message, count_resolved_threads_for, drop_thread_pending_message,
    link_thread, list_coordinators, list_open_threads_for, list_threads_for, now_iso,
    read_coordinator, read_thread, set_thread_observed_working, set_thread_pending_message,
    set_thread_resolved, unlink_thread, write_coordinator, CoordinatorMemoryNote,
    CoordinatorRecord, SessionKey, ThreadRecord, COORDINATOR_GOAL_MAX_CHARS,
    COORDINATOR_INSTRUCTIONS_MAX_CHARS, COORDINATOR_MEMORY_MAX_NOTES,
    COORDINATOR_MEMORY_NOTE_MAX_CHARS,
};
use super::state::{ThreadProgress, ThreadState};
use crate::domain::{DomainRepository, DomainStateError};
use crate::ids::create_global_session_ref;
use crate::presentation::{
    effective_lifecycle_state, presentation_activity, project_session_title,
};

/// What an endpoint answered, plus the sessions whose presentation changed.
pub struct CoordinatorEndpointOutput {
    pub result: Value,
    pub changed_sessions: Vec<SessionKey>,
}

pub const COORDINATOR_ENDPOINTS: &[&str] = &[
    "/api/readCoordinator",
    "/api/readCoordinatorThreads",
    "/api/readCoordinatorRunningThreads",
    "/api/listCoordinators",
    "/api/updateCoordinator",
    "/api/linkCoordinatorThread",
    "/api/unlinkCoordinatorThread",
    "/api/setCoordinatorThreadResolved",
    super::task_wait::ENDPOINT,
    "/api/renameCoordinatorThread",
    super::stays_here::ENDPOINT,
    "/api/coordinatorThreadTitleReminder",
    "/api/checkAgentSessionWrite",
    "/api/coordinatorBoard",
    "/api/coordinatorWork",
    "/api/setMainCoordinator",
    super::remote_relay::READ_REMOTE_THREAD_WAIT_ENDPOINT,
    super::remote_relay::REPOINT_REMOTE_THREAD_ENDPOINT,
];

fn text(params: &Map<String, Value>, key: &str) -> Option<String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn required_ids(
    params: &Map<String, Value>,
    project_key: &str,
    session_key: &str,
) -> Result<SessionKey, DomainStateError> {
    match (text(params, project_key), text(params, session_key)) {
        (Some(project_id), Some(session_id)) => Ok((project_id, session_id)),
        _ => Err(DomainStateError::bad_request(format!(
            "This coordinator request needs {project_key} and {session_key}."
        ))),
    }
}

pub fn handle_coordinator_endpoint(
    endpoint_path: &str,
    db: &Connection,
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
) -> Result<CoordinatorEndpointOutput, DomainStateError> {
    match endpoint_path {
        "/api/readCoordinator" => {
            let key = required_ids(params, "projectId", "sessionId")?;
            let coordinator = resolve_coordinator(db, &key)?;
            // Fast path for the Goal & Instructions and Memory editors, which only need the
            // coordinator's own record and title and never consume the full thread list,
            // customization resolution, or compaction/idle scans. Older clients omit
            // `detailsOnly` and keep receiving the full view unchanged.
            if params.get("detailsOnly").and_then(Value::as_bool) == Some(true) {
                let session =
                    repository.get_session(&coordinator.project_id, &coordinator.session_id)?;
                let shared_memory =
                    super::project_shared::read_shared_memory(db, &coordinator.project_id);
                let shared_rules =
                    super::project_shared::read_shared_standing_rules(db, &coordinator.project_id);
                let shared_memory_rev =
                    super::project_shared::shared_memory_revision_of(&shared_memory);
                let shared_rules_rev =
                    super::project_shared::shared_rules_revision_of(&shared_rules);
                return Ok(CoordinatorEndpointOutput {
                    result: json!({
                        "coordinator": {
                            "globalRef": create_global_session_ref(repository.server_id.as_str(), &coordinator.project_id, &coordinator.session_id),
                            "projectId": coordinator.project_id,
                            "sessionId": coordinator.session_id,
                            "title": session.as_ref().map(session_title_of).unwrap_or_default(),
                            "goal": coordinator.goal,
                            "instructions": coordinator.instructions,
                            "memory": coordinator.memory_value(),
                            "standingRules": super::standing_rules::read_standing_rules(db, &coordinator.key()),
                            "sharedMemory": super::project_shared::shared_memory_value(&shared_memory),
                            "sharedMemoryRevision": shared_memory_rev,
                            "sharedStandingRules": shared_rules,
                            "sharedStandingRulesRevision": shared_rules_rev,
                            "createdAt": coordinator.created_at,
                        },
                        "generatedAt": Utc::now().to_rfc3339(),
                    }),
                    changed_sessions: Vec::new(),
                });
            }
            // WK-3: omit historical resolved threads by default so `readCoordinator` / `status`
            // stays fast and compact; pass `includeResolved: true` (CLI `--all-threads`) for full
            // thread history.
            let include_resolved = params
                .get("includeResolved")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let mut result =
                coordinator_view_with_options(db, repository, &coordinator, include_resolved)?;
            let coord_key = coordinator.key();
            result["compactionPolicy"] =
                super::compaction_policy::compaction_handoff_status(db, repository, &coord_key);
            if let Ok(roles) = super::role_addresses::roles_pointing_at_target(db, &coord_key) {
                if !roles.is_empty() {
                    result["roleAddresses"] = json!(roles
                        .iter()
                        .map(|r| r.canonical_address())
                        .collect::<Vec<_>>());
                }
            }
            // `ghostex coordinator status` asks for a new coordinator's first reply line, once
            // (settings.rs `take_first_reply_line`).
            if params.get("firstReply").and_then(Value::as_bool) == Some(true) {
                result["firstReplyLine"] =
                    json!(super::take_first_reply_line(db, repository, &coord_key)?);
            }
            Ok(CoordinatorEndpointOutput {
                result,
                changed_sessions: Vec::new(),
            })
        }
        // The board: read it, or add, move, note, mark done or drop an item (board.rs).
        "/api/coordinatorBoard" => {
            let key = required_ids(params, "projectId", "sessionId")?;
            // A coordinator's thread keeps none: an item it added here used to land under the
            // thread's own session where no panel reads it (W32, work-items review Card 1).
            if read_coordinator(db, &key.0, &key.1)?.is_none()
                && read_thread(db, &key.0, &key.1)?.is_some()
            {
                return Err(DomainStateError::bad_request(
                    super::session_work::THREAD_KEEPS_NONE,
                ));
            }
            // An ordinary session's Work panel answers, finishes and drops its own items too.
            if resolve_coordinator(db, &key).is_err() {
                super::session_work::require_session_work(repository, &key)?;
            }
            // The user rewrote the Work panel's Topic with a click (session_work.rs).
            if params.get("op").and_then(Value::as_str) == Some("topic") {
                let words = params
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let topic = super::session_work::write_topic(db, &key, words, true)?;
                return Ok(CoordinatorEndpointOutput {
                    result: json!({ "topic": topic }),
                    changed_sessions: Vec::new(),
                });
            }
            // The Being built list: the coordinator adds its own coming page, lists them, or the
            // user drops one (coming_pages.rs).
            if let Some(result) = super::coming_pages::handle_coming_pages_op(db, &key, params) {
                return Ok(CoordinatorEndpointOutput {
                    result: result?,
                    changed_sessions: Vec::new(),
                });
            }
            // "Don't show again" on the old How to use pill: the pill is gone, and every client is
            // told so (`introHidden` in panel.rs), so a window from before only gets that answer.
            if params.get("op").and_then(Value::as_str) == Some("hideIntro") {
                return Ok(CoordinatorEndpointOutput {
                    result: json!({ "introHidden": true }),
                    changed_sessions: Vec::new(),
                });
            }
            let threads = super::panel::cached_thread_rows(&key);
            let (result, _) = super::board::handle_board_request(db, &key, &threads, params)?;
            Ok(CoordinatorEndpointOutput {
                result,
                changed_sessions: Vec::new(),
            })
        }
        // The work items: list them, or add, update, ask, wait on, finish or drop one (work.rs).
        // Coordinators v2: an unresolved local worker thread may read and move its OWN attached
        // work item(s) (`list`, `show`, `now`, `step`, `ask`, `wait`, `done`) directly on its
        // coordinator's board, offloading routine ticket bookkeeping from the coordinator.
        "/api/coordinatorWork" => {
            let key = required_ids(params, "projectId", "sessionId")?;
            if read_coordinator(db, &key.0, &key.1)?.is_none() {
                if let Some(thread) = read_thread(db, &key.0, &key.1)? {
                    if !super::v2_rollout::is_coordinator_v2(db, &thread.coordinator_key()) {
                        return Err(DomainStateError::bad_request(
                            super::session_work::THREAD_KEEPS_NONE,
                        ));
                    }
                    if thread.is_resolved() {
                        return Err(DomainStateError::bad_request(
                            "This thread is already resolved and cannot edit work items.",
                        ));
                    }
                    let result = handle_worker_work_request(db, repository, &thread, params)?;
                    return Ok(CoordinatorEndpointOutput {
                        result,
                        changed_sessions: Vec::new(),
                    });
                }
            }
            // An ordinary session keeps its own while Work items is on (session_work.rs).
            let ordinary = match resolve_coordinator(db, &key) {
                Ok(_) => false,
                Err(_) => {
                    super::session_work::require_session_work(repository, &key)?;
                    true
                }
            };
            // The line at the top of the Work panel, for every session. Here it is an agent's:
            // the user's own rewrite comes through /api/coordinatorBoard, and stays theirs.
            if params.get("op").and_then(Value::as_str) == Some("topic") {
                let words = params
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let topic = super::session_work::write_topic(db, &key, words, false)?;
                return Ok(CoordinatorEndpointOutput {
                    result: json!({ "topic": topic }),
                    changed_sessions: Vec::new(),
                });
            }
            let threads = super::panel::cached_thread_rows(&key);
            let chat_tags = crate::session_chat_open_questions::asked_question_tags(&key.0, &key.1);
            // A coordinator's own Needs you to-dos hold their tags too (session_needs_you/).
            let ask_floor =
                crate::session_chat_open_questions::highest_question_tag(&key.0, &key.1)
                    .max(crate::session_needs_you::highest_tag(db, &key));
            // `fromThread`, `fromNeedsYou`, `byThread`, `byUser`, `setDown` and `screenTarget` are
            // gxserver's own marks, never a caller's.
            let mut params = params.clone();
            params.remove("fromThread");
            params.remove("fromNeedsYou");
            params.remove("byThread");
            params.remove("byUser");
            params.remove("setDown");
            params.remove("screenTarget");
            let (mut result, _) = super::work::handle_work_request(
                db, &key, &threads, &params, ask_floor, &chat_tags,
            )?;
            if params.get("op").and_then(Value::as_str).unwrap_or("list") == "list" {
                result["topic"] = super::session_work::read_topic(db, &key);
                result["ordinary"] = json!(ordinary);
                // CDXC:Coordinators 2026-12-04 DECISION: Q400 "Repeat until read": the turn-end
                // check (`item list --check`) repeats the "playbook changed" line at the end of
                // every turn until the coordinator re-reads its guide; the note under a message
                // still comes once.
                if !ordinary {
                    super::work::attach_unpasted_pages(&mut result, db, &key);
                    if let Ok(items) = super::work::list_work_items(db, &key) {
                        super::work_requests::attach_unlinked_requests(
                            &mut result,
                            db,
                            &key,
                            &items,
                        );
                    }
                    result["playbookNotice"] = json!(super::playbook::playbook_status_notice(
                        db, repository, &key
                    )?);
                }
            }
            if ordinary {
                super::session_work::name_agent_owner(&mut result);
            }
            Ok(CoordinatorEndpointOutput {
                result,
                changed_sessions: Vec::new(),
            })
        }
        // `ghostex coordinator resolve` asks a thread's own computer this before closing it there
        // (GitHub #1554): closing a coordinator stops these.
        "/api/readCoordinatorRunningThreads" => {
            let key = required_ids(params, "projectId", "sessionId")?;
            let is_coordinator = read_coordinator(db, &key.0, &key.1)?.is_some();
            let threads = if is_coordinator {
                running_threads_views(db, repository, &key)?
            } else {
                Vec::new()
            };
            Ok(CoordinatorEndpointOutput {
                result: json!({ "isCoordinator": is_coordinator, "threads": threads }),
                changed_sessions: Vec::new(),
            })
        }
        "/api/readCoordinatorThreads" => Ok(CoordinatorEndpointOutput {
            result: super::panel::read_coordinator_threads(&required_ids(
                params,
                "projectId",
                "sessionId",
            )?),
            changed_sessions: Vec::new(),
        }),
        "/api/listCoordinators" => {
            let project_id = text(params, "projectId");
            let include_all = params
                .get("includeAll")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            // The resolved threads from memory unless one changed (thread_reads.rs).
            let all_threads = super::read_all_threads(db)?;
            let threads = all_threads.ordered();
            let mains = super::main_coordinator::main_coordinators(db, repository);
            let mut rows = Vec::new();
            let mut hidden_stopped_count: usize = 0;
            for coordinator in list_coordinators(db)? {
                if project_id
                    .as_ref()
                    .is_some_and(|project_id| *project_id != coordinator.project_id)
                {
                    continue;
                }
                let Some(session) =
                    repository.get_session(&coordinator.project_id, &coordinator.session_id)?
                else {
                    continue;
                };
                let mut counts = Map::new();
                let mut open_thread_count: usize = 0;
                for thread in threads
                    .iter()
                    .filter(|thread| thread.coordinator_key() == coordinator.key())
                {
                    if !thread.is_resolved() {
                        open_thread_count += 1;
                    }
                    let thread_session =
                        repository.get_session(&thread.project_id, &thread.session_id)?;
                    let state = super::live::classify_thread_live(
                        thread_session.as_ref(),
                        ThreadProgress::of(thread),
                        &now_iso(),
                    );
                    let count = counts.entry(state.as_str().to_string()).or_insert(json!(0));
                    *count = json!(count.as_u64().unwrap_or(0) + 1);
                }
                let open_remote_thread_count =
                    super::remote_threads::list_remote_threads_for(db, &coordinator.key())
                        .map(|threads| threads.iter().filter(|t| t.resolved_at.is_none()).count())
                        .unwrap_or(0);
                let lifecycle_state = effective_lifecycle_state(&session);
                let is_main = mains.get(&coordinator.project_id) == Some(&coordinator.session_id);
                // CDXC:Coordinators 2026-12-27 WK-6: hide stopped non-main coordinators with zero
                // open local or remote threads from default `coordinator list` unless
                // `includeAll: true` (`--all`).
                if !include_all
                    && lifecycle_state == "stopped"
                    && !is_main
                    && open_thread_count == 0
                    && open_remote_thread_count == 0
                {
                    hidden_stopped_count += 1;
                    continue;
                }
                rows.push(json!({
                    "globalRef": create_global_session_ref(repository.server_id.as_str(), &coordinator.project_id, &coordinator.session_id),
                    "projectId": coordinator.project_id,
                    "sessionId": coordinator.session_id,
                    "title": session_title_of(&session),
                    "goal": coordinator.goal,
                    "lifecycleState": lifecycle_state,
                    "threadCounts": counts,
                    // Its project's main coordinator on this computer (main_coordinator.rs). An
                    // older gxserver leaves the field out, which the CLI reads as "needs an update".
                    "isMainCoordinator": is_main,
                }));
            }
            Ok(CoordinatorEndpointOutput {
                result: json!({
                    "coordinators": rows,
                    "hiddenStoppedCount": hidden_stopped_count,
                }),
                changed_sessions: Vec::new(),
            })
        }
        // Right-click > Make main coordinator (desktop, web build, phone).
        "/api/setMainCoordinator" => {
            let key = required_ids(params, "projectId", "sessionId")?;
            let changed = super::main_coordinator::set_main_coordinator(
                db,
                repository,
                &key,
                text(params, "pickedAfter").as_deref(),
            )?;
            Ok(CoordinatorEndpointOutput {
                result: json!({
                    "ok": true,
                    "projectId": key.0,
                    "sessionId": key.1,
                    "globalRef": create_global_session_ref(repository.server_id.as_str(), &key.0, &key.1),
                    // From before 15.1 nothing: such a computer's pick can't lead a project that
                    // is on several computers.
                    "pickedAt": super::main_coordinator::picked_at(db, &key),
                }),
                changed_sessions: changed,
            })
        }
        "/api/updateCoordinator" => {
            let key = required_ids(params, "projectId", "sessionId")?;
            let mut coordinator = resolve_coordinator(db, &key)?;
            let is_shared = params.get("shared").and_then(Value::as_bool) == Some(true);
            if is_shared {
                let (_, shared_info) = super::project_shared::apply_shared_memory_update(
                    db,
                    &coordinator.project_id,
                    params,
                )?;
                let mut view = coordinator_view_with_options(db, repository, &coordinator, false)?;
                view["shared"] = json!(true);
                if let Some(id) = shared_info.saved_id {
                    view["savedNoteId"] = json!(id);
                }
                if let Some(number) = shared_info.saved_number {
                    view["savedNoteNumber"] = json!(number);
                }
                if let Some(removed) = shared_info.removed_note {
                    view["removedNote"] = removed;
                }
                if !shared_info.replaced_notes.is_empty() {
                    view["replacedNotes"] = json!(shared_info.replaced_notes);
                }
                if !shared_info.overlapping_notes.is_empty() {
                    view["overlappingNotes"] = json!(shared_info.overlapping_notes);
                }
                if let Some(warn) = shared_info.bloat_warning {
                    view["bloatWarning"] = json!(warn);
                }
                if let Some(hint) = shared_info.release_hint {
                    view["releaseHint"] = json!(hint);
                }
                if let Some(hint) = shared_info.standing_rule_hint {
                    view["standingRuleHint"] = json!(hint);
                }
                return Ok(CoordinatorEndpointOutput {
                    result: view,
                    changed_sessions: vec![coordinator.key()],
                });
            }
            let expected_shared_rev = params
                .get("expectedSharedMemoryRevision")
                .or_else(|| params.get("sharedMemoryRevision"))
                .and_then(Value::as_str);
            let memory_info = super::playbook::in_write_transaction(db, |db| {
                // Re-read inside the write transaction so concurrent updates to this coordinator
                // or its project-shared memory never overwrite each other.
                let mut fresh = resolve_coordinator(db, &key)?;
                if let Some(shared_notes) = params.get("sharedMemory").and_then(Value::as_array) {
                    let strings: Vec<String> = shared_notes
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect();
                    super::project_shared::save_owner_shared_memory_checked(
                        db,
                        &fresh.project_id,
                        &strings,
                        expected_shared_rev,
                    )?;
                }
                let info = apply_update(db, &mut fresh, params)?;
                write_coordinator(db, &fresh)?;
                coordinator = fresh;
                Ok(info)
            })?;
            let mut view = coordinator_view_with_options(db, repository, &coordinator, false)?;
            if let Some(id) = memory_info.saved_id {
                view["savedNoteId"] = json!(id);
            }
            if let Some(number) = memory_info.saved_number {
                view["savedNoteNumber"] = json!(number);
            }
            if let Some(removed) = memory_info.removed_note {
                view["removedNote"] = removed;
            }
            if !memory_info.replaced_notes.is_empty() {
                view["replacedNotes"] = json!(memory_info.replaced_notes);
            }
            if !memory_info.overlapping_notes.is_empty() {
                view["overlappingNotes"] = json!(memory_info.overlapping_notes);
            }
            if let Some(warn) = memory_info.bloat_warning {
                view["bloatWarning"] = json!(warn);
            }
            if let Some(hint) = memory_info.release_hint {
                view["releaseHint"] = json!(hint);
            }
            if let Some(hint) = memory_info.standing_rule_hint {
                view["standingRuleHint"] = json!(hint);
            }
            Ok(CoordinatorEndpointOutput {
                result: view,
                changed_sessions: vec![coordinator.key()],
            })
        }
        "/api/linkCoordinatorThread" => {
            let coordinator_key =
                required_ids(params, "coordinatorProjectId", "coordinatorSessionId")?;
            let thread_key = required_ids(params, "projectId", "sessionId")?;
            let only_if_coordinator =
                params.get("onlyIfCoordinator").and_then(Value::as_bool) == Some(true);
            // A message from a coordinator to its own done thread reopens it, so the reply is
            // supervised and reported again; any other recipient is left alone. A reply the thread
            // finished while it was done goes back to the sender in this answer: the message has
            // just started a new turn, whose report would replace it. gxserver's send route already
            // reopens on the send itself (reopen.rs); this call is the `--queue` path's reopen and
            // an older CLI's, guarded by the time the CLI took before its send (`sentAtMs`), and a
            // confirmation (`messageDelivered`) only acknowledges the delivery.
            if params.get("reopenOnly").and_then(Value::as_bool) == Some(true) {
                let thread = read_thread(db, &thread_key.0, &thread_key.1)?
                    .filter(|thread| thread.coordinator_key() == coordinator_key);
                if params.get("messageDelivered").and_then(Value::as_bool) == Some(true) {
                    if let (Some(thread), Some(send_id)) =
                        (thread.as_ref(), text(params, "sendRequestId"))
                    {
                        acknowledge_thread_pending_message(
                            db,
                            &thread.project_id,
                            &thread.session_id,
                            &send_id,
                        )?;
                    }
                    return Ok(CoordinatorEndpointOutput {
                        result: json!({ "linked": false, "reopened": false, "heldReport": null, "watchingDelivery": false }),
                        changed_sessions: Vec::new(),
                    });
                }
                let send_ms = params
                    .get("sentAtMs")
                    .and_then(Value::as_i64)
                    .filter(|sent| *sent <= Utc::now().timestamp_millis());
                let plan = match (thread.as_ref(), send_ms) {
                    (Some(_), Some(send_ms)) => {
                        super::reopen::prepare_reopen(db, repository, &thread_key, send_ms, |_| {
                            true
                        })?
                    }
                    _ => None,
                };
                let (reopened, held_report) = match plan {
                    Some(plan) => {
                        if super::reopen::apply_reopen(db, repository, &plan, None)? {
                            (true, plan.held_report)
                        } else {
                            (false, None)
                        }
                    }
                    None => (false, None),
                };
                let watching = thread.is_some() && watch_pending_message(db, &thread_key, params)?;
                return Ok(CoordinatorEndpointOutput {
                    result: json!({ "linked": false, "reopened": reopened, "heldReport": held_report, "watchingDelivery": watching }),
                    changed_sessions: if reopened {
                        vec![thread_key]
                    } else {
                        Vec::new()
                    },
                });
            }
            if read_coordinator(db, &coordinator_key.0, &coordinator_key.1)?.is_none() {
                if only_if_coordinator {
                    return Ok(CoordinatorEndpointOutput {
                        result: json!({ "linked": false }),
                        changed_sessions: Vec::new(),
                    });
                }
                return Err(DomainStateError::not_found(
                    "That session is not a coordinator.",
                ));
            }
            if coordinator_key == thread_key {
                return Err(DomainStateError::bad_request(
                    "A coordinator cannot be its own thread.",
                ));
            }
            if repository
                .get_session(&thread_key.0, &thread_key.1)?
                .is_none()
            {
                return Err(DomainStateError::not_found(
                    "The thread session does not exist.",
                ));
            }
            let task = text(params, "task").unwrap_or_default();
            let moved_from_other = read_thread(db, &thread_key.0, &thread_key.1)?
                .is_some_and(|existing| existing.coordinator_key() != coordinator_key);
            link_thread(
                db,
                &thread_key.0,
                &thread_key.1,
                &coordinator_key.0,
                &coordinator_key.1,
                &task,
            )?;
            if moved_from_other {
                let _ = super::clear_read_grants(db, &thread_key.0, &thread_key.1);
                // If another coordinator originally started this session, move that ownership mark
                // too so merged worktree auto-cleanup stays attached to the adopting coordinator
                // (ordinary user-created sessions keep no mark).
                let _ = db.execute(
                    &format!(
                        "UPDATE sessions SET runtimeSettingsJson = json_set(runtimeSettingsJson, '$.{STARTED_BY_COORDINATOR_KEY}', json(?3)) \
                         WHERE projectId = ?1 AND sessionId = ?2 AND json_type(runtimeSettingsJson, '$.{STARTED_BY_COORDINATOR_KEY}') IS NOT NULL"
                    ),
                    rusqlite::params![
                        thread_key.0,
                        thread_key.1,
                        json!({
                            "coordinatorProjectId": coordinator_key.0,
                            "coordinatorSessionId": coordinator_key.1,
                        })
                        .to_string()
                    ],
                );
            } else {
                // What the thread starts with, so a later change reaches it (thread_rules.rs).
                // On a cross-coordinator move, keep the prior snapshot so the adopting coordinator's
                // next message delivers any standing-instruction diff.
                let briefed = params
                    .get(STARTED_BY_COORDINATOR_KEY)
                    .and_then(Value::as_bool)
                    == Some(true);
                super::record_thread_rules(db, &thread_key, &coordinator_key, briefed)?;
            }
            super::keep_thread_under_coordinator(
                repository,
                &thread_key.0,
                &thread_key.1,
                &now_iso(),
            )?;
            // `start-thread` and `agents create` made this session for the coordinator, so it is
            // the coordinator's own work, never the user's: what the merged-thread cleanup tests
            // (server/work_cleanup_threads.rs). `coordinator link` of an existing session sets none.
            if params
                .get(STARTED_BY_COORDINATOR_KEY)
                .and_then(Value::as_bool)
                == Some(true)
            {
                db.execute(
                    &format!(
                        "UPDATE sessions SET runtimeSettingsJson = json_set(COALESCE(runtimeSettingsJson, '{{}}'), '$.{STARTED_BY_COORDINATOR_KEY}', json(?3)) WHERE projectId = ?1 AND sessionId = ?2"
                    ),
                    rusqlite::params![
                        thread_key.0,
                        thread_key.1,
                        json!({
                            "coordinatorProjectId": coordinator_key.0,
                            "coordinatorSessionId": coordinator_key.1,
                        })
                        .to_string()
                    ],
                )
                .map_err(super::records::sql_error)?;
                // Only `start-thread` and `agents create` set the flag, so a re-link is not counted.
                crate::telemetry::feature_used("coordinator", "thread_started", Some("cli"));
            }
            // A thread started for a Live page puts it on the user's Being built list
            // (coming_pages.rs): named by `--page`, or found in its brief. A session linked by
            // `coordinator link` adds one only when `--page` names it.
            let started = params
                .get(STARTED_BY_COORDINATOR_KEY)
                .and_then(Value::as_bool)
                == Some(true);
            let page = text(params, "page");
            let thread_title = text(params, "title")
                .or_else(|| {
                    repository
                        .get_session(&thread_key.0, &thread_key.1)
                        .ok()
                        .flatten()
                        .map(|session| session_title_of(&session))
                })
                .unwrap_or_default();
            if started || page.is_some() {
                super::coming_pages::note_thread_page(
                    db,
                    &coordinator_key,
                    None,
                    &thread_key,
                    &task,
                    page.as_deref(),
                    text(params, "pageAsk").as_deref(),
                    &thread_title,
                );
            }
            // Coordinators v2: auto-attach or auto-create a `moving` work item on `start-thread`
            // (unless `noItem: true`), link any `--link` / GitHub issue & PR URLs, and link the
            // `--from` or newest unlinked user request so coordinators skip manual `item add`.
            let no_item = params.get("noItem").and_then(Value::as_bool) == Some(true);
            let is_v2 = super::v2_rollout::is_coordinator_v2(db, &coordinator_key);
            let auto_item_ref = if started && !no_item && is_v2 {
                auto_attach_thread_work_item(
                    db,
                    &coordinator_key,
                    None,
                    &thread_key,
                    &thread_title,
                    &task,
                    params,
                )
            } else {
                None
            };
            let watching = watch_pending_message(db, &thread_key, params)?;
            let mut result = json!({
                "linked": true,
                "watchingDelivery": watching,
                "globalRef": create_global_session_ref(repository.server_id.as_str(), &thread_key.0, &thread_key.1),
            });
            if let Some(item_ref) = auto_item_ref {
                result["itemRef"] = json!(item_ref);
            }
            if started && is_v2 {
                if let Some(hint) =
                    super::huge_prompt::start_split_hint(db, &coordinator_key, &result, params)
                {
                    result["splitHint"] = json!(hint);
                }
            }
            Ok(CoordinatorEndpointOutput {
                result,
                changed_sessions: vec![thread_key],
            })
        }
        "/api/unlinkCoordinatorThread" => {
            let coordinator_key =
                required_ids(params, "coordinatorProjectId", "coordinatorSessionId")?;
            let thread_key = required_ids(params, "projectId", "sessionId")?;
            if read_thread(db, &thread_key.0, &thread_key.1)?
                .filter(|thread| thread.coordinator_key() == coordinator_key)
                .is_none()
            {
                return Err(DomainStateError::not_found(
                    "That session is not a thread of this coordinator, so it was not unlinked.",
                ));
            }
            unlink_thread(db, &thread_key.0, &thread_key.1)?;
            // What its coordinator handed it to read goes with the link (read_grants.rs).
            super::clear_read_grants(db, &thread_key.0, &thread_key.1);
            // Now the user's own session: no longer a lean Codex worker (agents/codex_lean.rs), nor
            // the coordinator's work.
            db.execute(
                &format!(
                    "UPDATE sessions SET runtimeSettingsJson = json_remove(runtimeSettingsJson, '$.{}', '$.{STARTED_BY_COORDINATOR_KEY}') WHERE projectId = ?1 AND sessionId = ?2",
                    crate::agents::codex_lean::COORDINATOR_THREAD_KEY
                ),
                rusqlite::params![thread_key.0, thread_key.1],
            )
            .map_err(super::records::sql_error)?;
            Ok(CoordinatorEndpointOutput {
                result: json!({
                    "unlinked": true,
                    "globalRef": create_global_session_ref(repository.server_id.as_str(), &thread_key.0, &thread_key.1),
                }),
                changed_sessions: vec![thread_key],
            })
        }
        "/api/setCoordinatorThreadResolved" => {
            let thread_key = required_ids(params, "projectId", "sessionId")?;
            let resolved = params
                .get("resolved")
                .and_then(Value::as_bool)
                .ok_or_else(|| DomainStateError::bad_request("Say resolved: true or false."))?;
            let Some(thread) = read_thread(db, &thread_key.0, &thread_key.1)? else {
                return Err(DomainStateError::not_found(
                    "That session is not a coordinator thread.",
                ));
            };
            let close_session =
                resolved && params.get("closeSession").and_then(Value::as_bool) == Some(true);
            let mut stopped_threads = Vec::new();
            if close_session {
                refuse_closing_unfinished(repository, &thread)?;
                let running = running_threads_views(db, repository, &thread_key)?;
                if !running.is_empty() {
                    if params.get("force").and_then(Value::as_bool) != Some(true) {
                        return Err(DomainStateError {
                            code: "coordinatorThreadsRunning",
                            message: format!(
                                "It is a coordinator with {} running: {}. Its session was not closed, because closing it stops them. Wait for them, pass --keep-open to only mark it done, or --force to stop them too.",
                                running_threads_count(running.len()),
                                running_threads_names(&running)
                            ),
                        });
                    }
                    stopped_threads = running;
                }
            }
            let held = (!resolved && thread.is_resolved())
                .then(|| held_reply(repository, &thread))
                .flatten();
            let changed = set_thread_resolved(db, &thread_key.0, &thread_key.1, resolved)?;
            if resolved {
                super::read_grants::clear_read_grants(db, &thread_key.0, &thread_key.1);
            }
            // Seen working, so the supervisor reports the held reply once the thread is idle.
            if held.is_some() {
                set_thread_observed_working(db, &thread_key.0, &thread_key.1)?;
            }
            // Resolving never parks (see `set_parked`); a reopen still takes a thread out of Parked.
            if changed && !resolved {
                set_parked(repository, &thread_key, false)?;
            }
            let thread = read_thread(db, &thread_key.0, &thread_key.1)?
                .ok_or_else(|| DomainStateError::not_found("The thread disappeared."))?;
            let view = thread_view(repository, &thread)?;
            Ok(CoordinatorEndpointOutput {
                result: json!({ "changed": changed, "thread": view, "stoppedThreads": stopped_threads }),
                changed_sessions: vec![thread_key],
            })
        }
        super::task_wait::ENDPOINT => {
            let key = required_ids(params, "projectId", "sessionId")?;
            let result = super::task_wait::handle(repository, &key, params)?;
            let changed_sessions = if params.get("op").and_then(Value::as_str) == Some("poll") {
                vec![]
            } else {
                vec![key]
            };
            Ok(CoordinatorEndpointOutput {
                result,
                changed_sessions,
            })
        }
        "/api/renameCoordinatorThread" => {
            let (result, thread_key) = super::rename::rename_thread(repository, db, params)?;
            Ok(CoordinatorEndpointOutput {
                result,
                changed_sessions: vec![thread_key],
            })
        }
        super::stays_here::ENDPOINT => {
            let (result, thread_key) = super::stays_here::keep_thread_here(repository, db, params)?;
            Ok(CoordinatorEndpointOutput {
                result,
                changed_sessions: vec![thread_key],
            })
        }
        "/api/coordinatorThreadTitleReminder" => Ok(CoordinatorEndpointOutput {
            result: super::rename::read_thread_title_reminder(repository, db, params)?,
            changed_sessions: Vec::new(),
        }),
        "/api/checkAgentSessionWrite" => Ok(CoordinatorEndpointOutput {
            result: super::thread_messages::read_agent_session_write_check(db, params)?,
            changed_sessions: Vec::new(),
        }),
        super::remote_relay::READ_REMOTE_THREAD_WAIT_ENDPOINT => Ok(CoordinatorEndpointOutput {
            result: super::remote_relay::read_remote_thread_wait(repository, params)?,
            changed_sessions: Vec::new(),
        }),
        super::remote_relay::REPOINT_REMOTE_THREAD_ENDPOINT => {
            let (result, changed_session) =
                super::remote_relay::repoint_remote_thread(repository, params)?;
            Ok(CoordinatorEndpointOutput {
                result,
                changed_sessions: changed_session.into_iter().collect(),
            })
        }
        _ => Err(DomainStateError::not_found(format!(
            "{endpoint_path} is not a coordinator endpoint."
        ))),
    }
}

/// CDXC:Coordinators 2026-10-04 WHY:
/// A coordinator moved on from a follow-up the CLI reported as accepted while it sat unsent in the thread's input box, and the thread waited idle with nobody told. Every message a coordinator hands its thread (`pendingMessage` on the link call that `start-thread`, `agents create` and `agents send` already make) is watched by the supervisor until the thread's transcript records it; if the thread goes idle without it, the coordinator gets an "undelivered" thread report, so a coordinator that ignored the CLI's answer still learns. Ghostex reports instead of resending: a transcript it cannot see yet is not proof the message was lost, and a resent brief makes a thread do the work twice.
/// SEE-ALSO: server/src/server/coordinator_runtime/ (the supervisor's check), server/src/coordinators/delivery.rs (the shared transcript match).
fn watch_pending_message(
    db: &Connection,
    thread_key: &SessionKey,
    params: &Map<String, Value>,
) -> Result<bool, DomainStateError> {
    // The sender read the message in the thread's transcript itself (`delivered`, `started`).
    if params.get("messageDelivered").and_then(Value::as_bool) == Some(true) {
        drop_thread_pending_message(db, &thread_key.0, &thread_key.1)?;
        return Ok(false);
    }
    let Some(excerpt) = text(params, "pendingMessage")
        .map(|message| super::delivery::pending_message_excerpt(&message))
        .filter(|excerpt| !super::delivery::delivery_needles(excerpt).is_empty())
    else {
        return Ok(false);
    };
    let now = Utc::now();
    let sent_at = params
        .get("sentAtMs")
        .and_then(Value::as_i64)
        .and_then(chrono::DateTime::from_timestamp_millis)
        .filter(|sent_at| *sent_at <= now)
        .unwrap_or(now)
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    set_thread_pending_message(
        db,
        &thread_key.0,
        &thread_key.1,
        &excerpt,
        &sent_at,
        text(params, "sendRequestId").as_deref(),
    )?;
    Ok(true)
}

/// How far a finished turn's end stamp may sit before the working stamp and still be that same
/// turn (a late hook/plugin report stamped right after the turn ended, same slack as
/// `opencode_turn_activity::IDLE_STAMP_SLACK_MS`).
const TURN_END_SLACK_MS: i64 = 2_000;

/// A thread whose session the resolve is about to close must have nothing left running: closing
/// stops its agent mid-turn or under an unanswered question.
///
/// CDXC:Coordinators 2026-11-23 FIX:
/// GitHub #721: OpenCode threads whose last turn already finished with a final report were refused
/// by `coordinator resolve` because leftover idle shells kept the session marked working. When the
/// thread has run, has no pending message, retry, compaction or active subagent fleet, and its
/// live OpenCode service or transcript confirms the last turn finished before/with the current
/// working stint, allow resolving and closing its session.
fn refuse_closing_unfinished(
    repository: &DomainRepository<'_>,
    thread: &ThreadRecord,
) -> Result<(), DomainStateError> {
    let session = repository.get_session(&thread.project_id, &thread.session_id)?;
    let progress = ThreadProgress {
        resolved: false,
        ..ThreadProgress::of(thread)
    };
    match super::live::classify_thread_live(session.as_ref(), progress, &now_iso()) {
        ThreadState::Working => {
            if session
                .as_ref()
                .is_some_and(|session| finished_with_only_leftover_shells(session, thread))
            {
                return Ok(());
            }
            Err(DomainStateError::bad_request(
                "The thread is still working, so its session was not closed. Wait for its report, or pass --keep-open to only mark it done.",
            ))
        }
        ThreadState::Waiting => Err(DomainStateError::bad_request(
            "The thread is waiting for an answer, so its session was not closed. Answer it first, or pass --keep-open to only mark it done.",
        )),
        _ => Ok(()),
    }
}

/// The running threads of a coordinator (`running_threads_under`), as short rows the CLI and the
/// refusal name: an empty list for a session that is no coordinator.
fn running_threads_views(
    db: &Connection,
    repository: &DomainRepository<'_>,
    coordinator: &SessionKey,
) -> Result<Vec<Value>, DomainStateError> {
    if read_coordinator(db, &coordinator.0, &coordinator.1)?.is_none() {
        return Ok(Vec::new());
    }
    let now = now_iso();
    super::close::running_threads_under(db, repository, coordinator)?
        .iter()
        .map(|thread| {
            let session = repository.get_session(&thread.project_id, &thread.session_id)?;
            let progress = ThreadProgress {
                resolved: false,
                ..ThreadProgress::of(thread)
            };
            let state = super::live::classify_thread_live(session.as_ref(), progress, &now);
            Ok(json!({
                "globalRef": create_global_session_ref(repository.server_id.as_str(), &thread.project_id, &thread.session_id),
                "projectId": thread.project_id,
                "sessionId": thread.session_id,
                "title": session.as_ref().map(session_title_of).unwrap_or_default(),
                "state": state.as_str(),
            }))
        })
        .collect()
}

/// "1 thread" / "3 threads".
pub fn running_threads_count(count: usize) -> String {
    if count == 1 {
        "1 thread".to_string()
    } else {
        format!("{count} threads")
    }
}

/// The running threads by title and ref, for a refusal or the `--force` report.
pub fn running_threads_names(threads: &[Value]) -> String {
    let names = threads
        .iter()
        .filter(|thread| !thread["globalRef"].as_str().unwrap_or_default().is_empty())
        .map(|thread| {
            let reference = thread["globalRef"].as_str().unwrap_or_default();
            match thread["title"]
                .as_str()
                .map(str::trim)
                .filter(|t| !t.is_empty())
            {
                Some(title) => format!("\"{title}\" ({reference})"),
                None => reference.to_string(),
            }
        })
        .collect::<Vec<_>>();
    if names.is_empty() {
        // A computer on an older Ghostex counts them without names (ghostex_cli/coordinator/threads.rs).
        return "their names need a newer Ghostex on that computer".to_string();
    }
    names.join(", ")
}

/// Whether a thread classified as `Working` has actually finished its newest turn and is only
/// held working by leftover idle shells (or a stale working claim from that finished turn).
fn finished_with_only_leftover_shells(session: &Value, thread: &ThreadRecord) -> bool {
    if !ThreadProgress::of(thread).has_run
        || thread.pending_message.is_some()
        || crate::accounts::api_errors::quick_retry_pending(session)
        || crate::session_chat_compacting::session_chat_compacting_detected_at(session).is_some()
        || crate::session_chat_compacting::session_chat_fleet_detected_at(session).is_some()
    {
        return false;
    }
    if crate::session_chat_follower::session_chat_agent_for_session(session).as_deref()
        == Some("opencode")
    {
        if let Some(finished) = crate::session_chat_opencode::lead_turn_finished(session) {
            return finished;
        }
    }
    let mut gate = crate::session_chat_queue_runtime::SessionChatTranscriptGate::default();
    let Some(lifecycle) = gate.lifecycle(session) else {
        return false;
    };
    if lifecycle.state == crate::session_chat::SessionChatTurnLifecycleState::Working {
        return false;
    }
    let working_started_ms = session
        .pointer("/runtimeSettings/agentActivity/workingStartedAt")
        .or_else(|| session.pointer("/runtimeSettings/agentActivity/lastChangedAt"))
        .and_then(Value::as_str)
        .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
        .map(|at| at.timestamp_millis());
    match (lifecycle.timestamp, working_started_ms) {
        (Some(ended_ms), Some(started_ms)) => ended_ms + TURN_END_SLACK_MS >= started_ms,
        (Some(_), None) => true,
        (None, _) => thread.reported_at.is_some() && !thread.observed_working,
    }
}

/// CDXC:Coordinators 2026-10-01 DECISION:
/// User: "If I close those threads in the sidebar, would we still be able to reopen them and send there later if needed? Can we start doing this to make the sidebar less cluttered? Instead of moving them to Parked." So `ghostex coordinator resolve` closes a finished thread's session (`closeSession`, which skips parking) and `reopen` or a coordinator's message resumes the same conversation. Only `resolve --keep-open` still parks a done thread, so the sidebar's Sessions list keeps only the work in flight, and reopening unparks it. Supersedes the 2026-09-30 rule that every done thread was parked.
///
/// CDXC:Coordinators 2026-11-14 DECISION:
/// User: "i want u to stop parking sessions that are created by the coordinator after they're done. they should just always appear under the agent that created them, never get moved to parked". Ghostex never parks a coordinator's thread: `resolve --keep-open` (and Mark Thread Done with the session kept open) only marks it done, so it stays under its coordinator, drawn as done, and the Work panel's Clean up leaves a thread unparked too (route_http/work_links.rs). Since 2026-11-25 the user cannot park one either (thread_shelves.rs). A reopen still unparks, so a thread the coordinator takes up again is back in its tree. Storage migration 0079 unparked, once, the done threads earlier versions had parked. Supersedes the 2026-10-01 rule that `--keep-open` parks a done thread.
pub(super) fn set_parked(
    repository: &DomainRepository<'_>,
    key: &SessionKey,
    parked: bool,
) -> Result<(), DomainStateError> {
    let Some(session) = repository.get_session(&key.0, &key.1)? else {
        return Ok(());
    };
    if session
        .get("isParked")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        == parked
    {
        return Ok(());
    }
    let mut update = Map::new();
    update.insert("projectId".to_string(), json!(key.0));
    update.insert("sessionId".to_string(), json!(key.1));
    update.insert("isParked".to_string(), Value::Bool(parked));
    repository.update_session(&update)?;
    Ok(())
}

/// CDXC:Coordinators 2026-11-10 WHY:
/// The supervisor skips a resolved thread, and resolving clears `observedWorking`, so a turn the thread finished while it was done was never reported after a reopen: the supervisor saw an idle thread it had not seen work (GitHub #541). The reply newer than the thread's last report is that held report; a reopen hands it back (the supervisor reports it, or `agents send` prints it).
pub(super) fn held_reply(
    repository: &DomainRepository<'_>,
    thread: &ThreadRecord,
) -> Option<String> {
    let session = repository
        .get_session(&thread.project_id, &thread.session_id)
        .ok()??;
    let (text, timestamp) = crate::notification_feed::body::last_assistant_message(&session)?;
    let reported = thread
        .reported_at
        .as_deref()
        .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
        .map(|time| time.timestamp_millis());
    match (timestamp, reported) {
        (Some(timestamp), Some(reported)) if timestamp <= reported => None,
        (None, Some(_)) => None,
        _ => Some(text),
    }
}

/// The coordinator a request names: the coordinator itself, or the coordinator of a thread.
fn resolve_coordinator(
    db: &Connection,
    key: &SessionKey,
) -> Result<CoordinatorRecord, DomainStateError> {
    if let Some(record) = read_coordinator(db, &key.0, &key.1)? {
        return Ok(record);
    }
    if let Some(thread) = read_thread(db, &key.0, &key.1)? {
        if let Some(record) = read_coordinator(
            db,
            &thread.coordinator_project_id,
            &thread.coordinator_session_id,
        )? {
            return Ok(record);
        }
    }
    Err(DomainStateError::not_found(
        "That session is not a coordinator. Create one with ghostex coordinator create.",
    ))
}

#[derive(Default)]
pub(super) struct MemoryUpdateInfo {
    saved_id: Option<String>,
    saved_number: Option<usize>,
    removed_note: Option<Value>,
    replaced_notes: Vec<Value>,
    overlapping_notes: Vec<Value>,
    bloat_warning: Option<String>,
    release_hint: Option<String>,
    standing_rule_hint: Option<String>,
}

/// Parses `replaces` (either a single ID/number like `M3`/`3` or a comma/array list) on
/// `/api/updateCoordinator` alongside `remember` (work-items review Card 8 + MEM-2).
fn parse_replace_selectors(params: &Map<String, Value>) -> Result<Vec<String>, DomainStateError> {
    let Some(raw) = params.get("replaces") else {
        return Ok(Vec::new());
    };
    let mut selectors = Vec::new();
    match raw {
        Value::Number(n) => {
            let v = n.as_u64().filter(|v| *v > 0).ok_or_else(|| {
                DomainStateError::bad_request("--replaces needs a positive note number or ID.")
            })?;
            selectors.push(v.to_string());
        }
        Value::String(s) => {
            for part in s.split(',') {
                let trimmed = part.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if !selectors
                    .iter()
                    .any(|seen: &String| seen.eq_ignore_ascii_case(trimmed))
                {
                    selectors.push(trimmed.to_string());
                }
            }
        }
        Value::Array(arr) => {
            for item in arr {
                let sel = match item {
                    Value::Number(n) => n.as_u64().filter(|v| *v > 0).map(|v| v.to_string()),
                    Value::String(s) => Some(s.trim().to_string()).filter(|s| !s.is_empty()),
                    _ => None,
                }
                .ok_or_else(|| {
                    DomainStateError::bad_request("--replaces needs note IDs or positive numbers.")
                })?;
                if !selectors
                    .iter()
                    .any(|seen: &String| seen.eq_ignore_ascii_case(&sel))
                {
                    selectors.push(sel);
                }
            }
        }
        Value::Null => {}
        _ => {
            return Err(DomainStateError::bad_request(
                "--replaces needs a note ID, number, or list of note IDs/numbers.",
            ));
        }
    }
    Ok(selectors)
}

/// Significant keywords and domain topic buckets for matching a new memory rule against older
/// notes that it may supersede (work-items review Card 8).
fn note_match_tokens(text: &str) -> std::collections::HashSet<String> {
    const STOP_WORDS: &[&str] = &[
        "the",
        "and",
        "for",
        "with",
        "that",
        "this",
        "from",
        "into",
        "when",
        "only",
        "never",
        "always",
        "use",
        "using",
        "keep",
        "make",
        "dont",
        "don",
        "not",
        "all",
        "any",
        "are",
        "was",
        "were",
        "have",
        "has",
        "will",
        "should",
        "must",
        "can",
        "after",
        "before",
        "about",
        "more",
        "most",
        "very",
        "just",
        "also",
        "then",
        "than",
        "them",
        "they",
        "their",
        "your",
        "you",
        "our",
        "user",
        "coordinator",
        "thread",
        "threads",
        "rule",
        "rules",
        "note",
        "notes",
        "work",
        "item",
        "items",
    ];
    const TOPIC_BUCKETS: &[(&str, &[&str])] = &[
        (
            "topic:models",
            &[
                "claude",
                "opus",
                "sonnet",
                "haiku",
                "codex",
                "neon",
                "gemini",
                "opencode",
                "agy",
                "antigravity",
                "model",
                "models",
                "effort",
                "xhigh",
            ],
        ),
        (
            "topic:smoke",
            &[
                "smoke",
                "smokes",
                "smoketest",
                "cleanup",
                "trash",
                "test-server",
            ],
        ),
        (
            "topic:merge",
            &["merge", "pr", "prs", "push", "draft", "review", "changelog"],
        ),
        (
            "topic:release",
            &[
                "release",
                "releases",
                "ota",
                "phone",
                "mobile",
                "testflight",
                "apk",
            ],
        ),
        (
            "topic:pages",
            &[
                "page",
                "pages",
                "live",
                "mockup",
                "mockups",
                "screenshot",
                "screenshots",
                "table",
            ],
        ),
    ];

    let mut tokens = std::collections::HashSet::new();
    let lower = text.to_ascii_lowercase();
    for raw in lower.split(|c: char| !c.is_ascii_alphanumeric() && c != '-') {
        let word = raw.trim_matches('-');
        if word.len() < 3 || STOP_WORDS.contains(&word) {
            continue;
        }
        tokens.insert(word.to_string());
        for (bucket, members) in TOPIC_BUCKETS {
            if members.contains(&word) {
                tokens.insert((*bucket).to_string());
            }
        }
    }
    tokens
}

pub(super) fn find_overlapping_notes_for(
    memory: &[CoordinatorMemoryNote],
    new_text: &str,
    skip_index: Option<usize>,
) -> Vec<Value> {
    find_overlapping_notes(memory, new_text, skip_index)
}

fn find_overlapping_notes(
    memory: &[CoordinatorMemoryNote],
    new_text: &str,
    skip_index: Option<usize>,
) -> Vec<Value> {
    let incoming = note_match_tokens(new_text);
    if incoming.is_empty() {
        return Vec::new();
    }
    let mut matches: Vec<(usize, usize, Value)> = Vec::new();
    for (idx, existing) in memory.iter().enumerate() {
        if Some(idx) == skip_index || existing.text.eq_ignore_ascii_case(new_text) {
            continue;
        }
        let existing_tokens = note_match_tokens(&existing.text);
        let mut shared: Vec<String> = incoming.intersection(&existing_tokens).cloned().collect();
        if shared.is_empty() {
            continue;
        }
        let has_topic = shared.iter().any(|t| t.starts_with("topic:"));
        let word_matches = shared.iter().filter(|t| !t.starts_with("topic:")).count();
        if !has_topic && word_matches < 2 {
            continue;
        }
        shared.sort();
        let display_shared: Vec<String> = shared
            .into_iter()
            .map(|t| {
                t.strip_prefix("topic:")
                    .map_or(t.clone(), |b| b.to_string())
            })
            .collect();
        let score = word_matches * 2 + usize::from(has_topic);
        matches.push((
            score,
            idx,
            json!({
                "id": existing.id,
                "number": idx + 1,
                "text": existing.text,
                "shared": display_shared,
            }),
        ));
    }
    matches.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    matches.into_iter().take(5).map(|(_, _, v)| v).collect()
}

pub(super) fn apply_update(
    db: &Connection,
    coordinator: &mut CoordinatorRecord,
    params: &Map<String, Value>,
) -> Result<MemoryUpdateInfo, DomainStateError> {
    let mut info = MemoryUpdateInfo::default();
    let coord_key = coordinator.key();
    if let Some(goal) = params.get("goal").and_then(Value::as_str) {
        let goal = goal.trim();
        if goal.chars().count() > COORDINATOR_GOAL_MAX_CHARS {
            return Err(DomainStateError::bad_request(format!(
                "Keep the goal under {COORDINATOR_GOAL_MAX_CHARS} characters; put details in the instructions."
            )));
        }
        coordinator.goal = goal.to_string();
    }
    if let Some(instructions) = params.get("instructions").and_then(Value::as_str) {
        let instructions = instructions.trim();
        if instructions.chars().count() > COORDINATOR_INSTRUCTIONS_MAX_CHARS {
            return Err(DomainStateError::bad_request(format!(
                "Standing instructions are limited to {COORDINATOR_INSTRUCTIONS_MAX_CHARS} characters."
            )));
        }
        coordinator.instructions = instructions.to_string();
    }
    // The whole list at once, from a client's Memory editor: notes kept keep their ID and date.
    if let Some(notes) = params.get("memory").and_then(Value::as_array) {
        let mut memory: Vec<CoordinatorMemoryNote> = Vec::new();
        for note in notes.iter().filter_map(Value::as_str) {
            let note = note.split_whitespace().collect::<Vec<_>>().join(" ");
            if note.is_empty()
                || memory
                    .iter()
                    .any(|kept| kept.text.eq_ignore_ascii_case(&note))
            {
                continue;
            }
            if note.chars().count() > COORDINATOR_MEMORY_NOTE_MAX_CHARS {
                return Err(DomainStateError::bad_request(format!(
                    "Keep a note to one line under {COORDINATOR_MEMORY_NOTE_MAX_CHARS} characters."
                )));
            }
            let existing = coordinator
                .memory
                .iter()
                .find(|existing| existing.text.eq_ignore_ascii_case(&note));
            let id = existing
                .map(|existing| existing.id.clone())
                .filter(|id| !id.is_empty())
                .unwrap_or_else(|| {
                    super::records::allocate_memory_note_id(db, &coord_key, &coordinator.memory)
                });
            let created_at = existing
                .map(|existing| existing.created_at.clone())
                .unwrap_or_else(now_iso);
            let until = existing.and_then(|existing| existing.until.clone());
            let for_release = existing.and_then(|existing| existing.for_release.clone());
            memory.push(CoordinatorMemoryNote {
                id,
                text: note,
                created_at,
                until,
                for_release,
            });
        }
        // One that came from another computer can have more, and has to stay savable.
        if memory.len() > COORDINATOR_MEMORY_MAX_NOTES.max(coordinator.memory.len()) {
            return Err(DomainStateError::bad_request(format!(
                "Memory holds {COORDINATOR_MEMORY_MAX_NOTES} notes. Forget or merge old ones first."
            )));
        }
        coordinator.memory = memory;
    }
    if let Some(note) = params.get("remember").and_then(Value::as_str) {
        let note = note.split_whitespace().collect::<Vec<_>>().join(" ");
        if note.is_empty() {
            return Err(DomainStateError::bad_request("The note is empty."));
        }
        if note.chars().count() > COORDINATOR_MEMORY_NOTE_MAX_CHARS {
            return Err(DomainStateError::bad_request(format!(
                "Keep a note to one line under {COORDINATOR_MEMORY_NOTE_MAX_CHARS} characters."
            )));
        }
        let now = now_iso();
        let current_version = crate::constants::GXSERVER_VERSION;
        let until = match params
            .get("until")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(raw) => {
                let valid = chrono::DateTime::parse_from_rfc3339(raw).is_ok()
                    || chrono::NaiveDate::parse_from_str(raw, "%Y-%m-%d").is_ok();
                if !valid {
                    return Err(DomainStateError::bad_request(
                        "Invalid --until value. Use YYYY-MM-DD (for example 2026-12-31) or an RFC3339 timestamp.",
                    ));
                }
                let probe = CoordinatorMemoryNote {
                    id: String::new(),
                    text: String::new(),
                    created_at: now.clone(),
                    until: Some(raw.to_string()),
                    for_release: None,
                };
                if probe.is_expired(&now, current_version) {
                    return Err(DomainStateError::bad_request(format!(
                        "--until {raw} is already in the past; pick today or a future date."
                    )));
                }
                Some(raw.to_string())
            }
            None => None,
        };
        let for_release = match params
            .get("forRelease")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(raw) => {
                let Some(parsed_rel) = super::later_hygiene::parse_semver_token(raw) else {
                    return Err(DomainStateError::bad_request(
                        "Invalid --for-release value. Use a version like 14.2.0.",
                    ));
                };
                let normalized = format!(
                    "{}.{}.{}",
                    parsed_rel.major, parsed_rel.minor, parsed_rel.patch
                );
                let probe = CoordinatorMemoryNote {
                    id: String::new(),
                    text: String::new(),
                    created_at: now.clone(),
                    until: None,
                    for_release: Some(normalized.clone()),
                };
                if probe.is_expired(&now, current_version) {
                    return Err(DomainStateError::bad_request(format!(
                        "Ghostex is already on {current_version}; use a future release version for --for-release or use --until <YYYY-MM-DD>."
                    )));
                }
                Some(normalized)
            }
            None => None,
        };
        let replace_selectors = parse_replace_selectors(params)?;
        if !replace_selectors.is_empty() {
            let mut indices: Vec<usize> = Vec::new();
            for sel in &replace_selectors {
                let idx = super::records::resolve_memory_selector(&coordinator.memory, sel)
                    .ok_or_else(|| {
                        DomainStateError::bad_request(format!(
                            "There is no note \"{sel}\". Run ghostex coordinator status memory to see note IDs (M1, M2, ...)."
                        ))
                    })?;
                if !indices.contains(&idx) {
                    indices.push(idx);
                }
            }
            indices.sort_unstable();
            for &idx in &indices {
                info.replaced_notes.push(json!({
                    "id": coordinator.memory[idx].id,
                    "number": idx + 1,
                    "text": coordinator.memory[idx].text,
                }));
            }
            let insert_at = indices[0];
            for &idx in indices.iter().rev() {
                coordinator.memory.remove(idx);
            }
            let existing_idx = coordinator
                .memory
                .iter()
                .position(|existing| existing.text.eq_ignore_ascii_case(&note));
            let final_idx = if let Some(idx) = existing_idx {
                if until.is_some() {
                    coordinator.memory[idx].until = until.clone();
                }
                if for_release.is_some() {
                    coordinator.memory[idx].for_release = for_release.clone();
                }
                idx
            } else {
                let id =
                    super::records::allocate_memory_note_id(db, &coord_key, &coordinator.memory);
                let pos = insert_at.min(coordinator.memory.len());
                coordinator.memory.insert(
                    pos,
                    CoordinatorMemoryNote {
                        id,
                        text: note.clone(),
                        created_at: now.clone(),
                        until: until.clone(),
                        for_release: for_release.clone(),
                    },
                );
                pos
            };
            info.saved_id = Some(coordinator.memory[final_idx].id.clone());
            info.saved_number = Some(final_idx + 1);
            info.overlapping_notes =
                find_overlapping_notes(&coordinator.memory, &note, Some(final_idx));
        } else {
            let existing_idx = coordinator
                .memory
                .iter()
                .position(|existing| existing.text.eq_ignore_ascii_case(&note));
            let final_idx = if let Some(idx) = existing_idx {
                if until.is_some() {
                    coordinator.memory[idx].until = until.clone();
                }
                if for_release.is_some() {
                    coordinator.memory[idx].for_release = for_release.clone();
                }
                idx
            } else {
                if coordinator.memory.len() >= COORDINATOR_MEMORY_MAX_NOTES {
                    return Err(DomainStateError::bad_request(format!(
                        "Memory holds {COORDINATOR_MEMORY_MAX_NOTES} notes. Replace an older note with `--replaces M<n>` or forget one first."
                    )));
                }
                let id =
                    super::records::allocate_memory_note_id(db, &coord_key, &coordinator.memory);
                coordinator.memory.push(CoordinatorMemoryNote {
                    id,
                    text: note.clone(),
                    created_at: now,
                    until: until.clone(),
                    for_release: for_release.clone(),
                });
                coordinator.memory.len() - 1
            };
            info.saved_id = Some(coordinator.memory[final_idx].id.clone());
            info.saved_number = Some(final_idx + 1);
            info.overlapping_notes =
                find_overlapping_notes(&coordinator.memory, &note, Some(final_idx));
        }
        info.bloat_warning = super::records::memory_bloat_warning(&coordinator.memory);
        info.release_hint =
            super::records::memory_release_hint(&note, until.as_deref(), for_release.as_deref());
        info.standing_rule_hint = super::records::memory_standing_rule_hint(&note);
    }
    if let Some(forget_val) = params.get("forget") {
        let sel = match forget_val {
            Value::Number(n) => n.as_u64().map(|v| v.to_string()),
            Value::String(s) => Some(s.trim().to_string()).filter(|s| !s.is_empty()),
            _ => None,
        };
        if let Some(sel) = sel {
            let index = super::records::resolve_memory_selector(&coordinator.memory, &sel)
                .ok_or_else(|| {
                    DomainStateError::bad_request(format!(
                        "There is no note \"{sel}\". Run ghostex coordinator status memory to see note IDs (M1, M2, ...)."
                    ))
                })?;
            let removed = coordinator.memory.remove(index);
            info.removed_note = Some(json!({
                "id": removed.id,
                "text": removed.text,
            }));
        }
    }
    Ok(info)
}

pub(crate) fn session_title_of(session: &Value) -> String {
    project_session_title(session)
        .get("displayTitle")
        .or_else(|| session.get("title"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// One thread as the CLI and the clients read it.
pub fn thread_view(
    repository: &DomainRepository<'_>,
    thread: &ThreadRecord,
) -> Result<Value, DomainStateError> {
    let session = repository.get_session(&thread.project_id, &thread.session_id)?;
    let generated_at = now_iso();
    let state = super::live::classify_thread_live(
        session.as_ref(),
        ThreadProgress::of(thread),
        &generated_at,
    );
    let mut view = json!({
        "globalRef": create_global_session_ref(repository.server_id.as_str(), &thread.project_id, &thread.session_id),
        "projectId": thread.project_id,
        "sessionId": thread.session_id,
        "state": state.as_str(),
        "task": thread.task.chars().take(300).collect::<String>(),
        "createdAt": thread.created_at,
        "reportedAt": thread.reported_at,
        "resolvedAt": thread.resolved_at,
        "lastReport": thread.last_report,
    });
    if let Some(note) = thread.last_note.as_deref().filter(|note| !note.is_empty()) {
        view["lastNote"] = json!(note);
    }
    if let Some(at) = thread.last_note_at.as_deref().filter(|at| !at.is_empty()) {
        view["lastNoteAt"] = json!(at);
    }
    if let Some(session) = session.as_ref() {
        view["title"] = json!(session_title_of(session));
        view["agentId"] = session.get("agentId").cloned().unwrap_or(Value::Null);
        view["lifecycleState"] = json!(effective_lifecycle_state(session));
        view["activity"] = json!(presentation_activity(session, &generated_at));
        if let Some(marker) = crate::worktree_sessions::read_worktree_session_marker(session) {
            view["branch"] = json!(marker.branch);
            view["worktreePath"] = json!(marker.path);
        }
        if state == ThreadState::Waiting {
            if let Some(prompt) = super::state::waiting_prompt(session) {
                view["waitingFor"] = json!(prompt.summary);
            }
        }
        if matches!(
            state,
            ThreadState::Working | ThreadState::Finished | ThreadState::Sleeping
        ) {
            if let Some(wait) = super::task_wait::detail(&thread.project_id, &thread.session_id) {
                view["taskWait"] = json!(wait);
                return Ok(view);
            }
        }
        // Times to judge a long step by (issue #427): when this working stint began, when its
        // transcript or screen last changed, and whether it has been quiet long enough to report.
        if state == ThreadState::Working {
            if let Some(started) =
                crate::presentation::session_effective_working_started_at(session, &generated_at)
            {
                view["workingStartedAt"] = json!(started);
            }
            if let Some(quiet) = super::stall::session_quiet(&thread.project_id, &thread.session_id)
            {
                if let Some(at) = quiet.last_output_at.and_then(super::stall::iso_from_ms) {
                    view["lastOutputAt"] = json!(at);
                }
                if quiet.stalled {
                    view["stalled"] = json!(true);
                    view["quietSince"] = json!(super::stall::iso_from_ms(quiet.quiet_since));
                }
                if quiet.stuck {
                    view["stuck"] = json!(true);
                }
            }
        }
    }
    Ok(view)
}

/// The coordinator, its memory and every thread, most urgent state first.
pub fn coordinator_view(
    db: &Connection,
    repository: &DomainRepository<'_>,
    coordinator: &CoordinatorRecord,
) -> Result<Value, DomainStateError> {
    coordinator_view_with_options(db, repository, coordinator, true)
}

/// The coordinator, its memory and its threads; when `include_resolved` is `false` (default on
/// `/api/readCoordinator`, WK-3), only open threads are serialized and `resolvedThreadCount`
/// reports how many historical done threads were omitted.
pub fn coordinator_view_with_options(
    db: &Connection,
    repository: &DomainRepository<'_>,
    coordinator: &CoordinatorRecord,
    include_resolved: bool,
) -> Result<Value, DomainStateError> {
    let session = repository.get_session(&coordinator.project_id, &coordinator.session_id)?;
    let local_threads = if include_resolved {
        list_threads_for(db, &coordinator.project_id, &coordinator.session_id)?
    } else {
        list_open_threads_for(db, &coordinator.project_id, &coordinator.session_id)?
    };
    let mut threads = local_threads
        .iter()
        .map(|thread| thread_view(repository, thread))
        .collect::<Result<Vec<_>, _>>()?;
    let all_remote = super::remote_threads::list_remote_threads_for(db, &coordinator.key())?;
    let resolved_remote_count = all_remote
        .iter()
        .filter(|r| r.resolved_at.is_some())
        .count();
    let resolved_local_count = if include_resolved {
        local_threads.iter().filter(|t| t.is_resolved()).count()
    } else {
        count_resolved_threads_for(db, &coordinator.project_id, &coordinator.session_id)?
    };
    let resolved_thread_count = resolved_local_count + resolved_remote_count;
    threads.extend(
        all_remote
            .iter()
            .filter(|r| include_resolved || r.resolved_at.is_none())
            .map(super::remote_threads::remote_thread_view),
    );
    let order = |state: &str| match state {
        "waiting" => ThreadState::Waiting.order(),
        "finished" => ThreadState::Finished.order(),
        "working" => ThreadState::Working.order(),
        "sleeping" | "unreachable" => ThreadState::Sleeping.order(),
        "closed" => ThreadState::Closed.order(),
        _ => ThreadState::Done.order(),
    };
    threads.sort_by_key(|thread| order(thread["state"].as_str().unwrap_or_default()));
    let playbook_notice =
        super::playbook::playbook_status_notice(db, repository, &coordinator.key())?;
    let paths = crate::paths::get_gxserver_paths(None);
    let mut custom = super::customize::resolve_customization(
        db,
        repository,
        &paths,
        Some(&coordinator.project_id),
    );
    super::control::config(db, &coordinator.key())?.customize(&mut custom);
    let shared_memory = super::project_shared::read_shared_memory(db, &coordinator.project_id);
    let shared_standing_rules =
        super::project_shared::read_shared_standing_rules(db, &coordinator.project_id);
    let shared_memory_rev = super::project_shared::shared_memory_revision_of(&shared_memory);
    let shared_rules_rev = super::project_shared::shared_rules_revision_of(&shared_standing_rules);
    Ok(json!({
        "coordinator": {
            "globalRef": create_global_session_ref(repository.server_id.as_str(), &coordinator.project_id, &coordinator.session_id),
            "projectId": coordinator.project_id,
            "sessionId": coordinator.session_id,
            "title": session.as_ref().map(session_title_of).unwrap_or_default(),
            "agentId": session.as_ref().and_then(|session| session.get("agentId").cloned()).unwrap_or(Value::Null),
            "goal": coordinator.goal,
            "instructions": coordinator.instructions,
            "memory": coordinator.memory_value(),
            "standingRules": super::standing_rules::read_standing_rules(db, &coordinator.key()),
            "sharedMemory": super::project_shared::shared_memory_value(&shared_memory),
            "sharedMemoryRevision": shared_memory_rev,
            "sharedStandingRules": shared_standing_rules,
            "sharedStandingRulesRevision": shared_rules_rev,
            "createdAt": coordinator.created_at,
            "version": super::v2_rollout::coordinator_release(db, &coordinator.key()).to_string(),
            "customization": {
                "mode": custom.mode.as_str(),
                "workerRules": custom.worker_rules,
                "workItems": custom.work_items,
                "inboxAndPages": custom.inbox_and_pages,
                "cloudSubworkers": custom.cloud_subworkers,
            },
        },
        "threads": threads,
        "resolvedThreadCount": resolved_thread_count,
        "threadsTruncated": !include_resolved && resolved_thread_count > 0,
        "playbookNotice": playbook_notice,
        "networkNotice": network_notice(),
        "workNotice": super::work::idle_notice_for(db, &coordinator.key()),
        "generatedAt": Utc::now().to_rfc3339(),
    }))
}

/// What `coordinator status` says while this computer is offline (CDXC:OfflineHold in
/// network_status): Ghostex holds its nudges and reports, so silence from the threads is expected.
fn network_notice() -> Option<String> {
    crate::network_status::offline_since().map(|since| {
        format!(
            "{} (since {}). Ghostex holds nudges, not-moving reports and reports to you until it's back, then sends one line saying so.",
            crate::network_status::OFFLINE_LABEL,
            crate::network_status::local_clock(since)
        )
    })
}

/// Coordinators v2: routes a worker thread's own `/api/coordinatorWork` call onto its parent
/// coordinator's work items, strictly scoped to items where `item.has_thread(thread)`.
fn handle_worker_work_request(
    db: &Connection,
    repository: &DomainRepository<'_>,
    thread: &ThreadRecord,
    raw_params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let op = text(raw_params, "op").unwrap_or_else(|| "list".to_string());
    let thread_key = thread.key();
    let coordinator = thread.coordinator_key();
    let threads = super::panel::cached_thread_rows(&coordinator);
    let items = super::work::list_work_items(db, &coordinator)?;
    let owns = |item: &super::work::WorkItem| {
        item.dropped_at.is_none() && item.has_thread(&thread_key.0, &thread_key.1)
    };
    let thread_title = repository
        .get_session(&thread_key.0, &thread_key.1)
        .ok()
        .flatten()
        .map(|s| session_title_of(&s))
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| thread_key.1.clone());

    match op.as_str() {
        "list" => {
            let owned_refs: std::collections::HashSet<String> = items
                .iter()
                .filter(|item| owns(item))
                .map(|item| item.reference())
                .collect();
            let mut params = raw_params.clone();
            params.insert("projectId".into(), json!(coordinator.0));
            params.insert("sessionId".into(), json!(coordinator.1));
            let (mut work, _) = super::work::handle_work_request(
                db,
                &coordinator,
                &threads,
                &params,
                0,
                &Default::default(),
            )?;
            if let Some(arr) = work.get_mut("items").and_then(Value::as_array_mut) {
                arr.retain(|row| {
                    row.get("ref")
                        .and_then(Value::as_str)
                        .is_some_and(|r| owned_refs.contains(r))
                });
            }
            if let Some(arr) = work.get_mut("asks").and_then(Value::as_array_mut) {
                arr.retain(|row| {
                    row.get("item")
                        .and_then(Value::as_str)
                        .is_some_and(|r| owned_refs.contains(r))
                });
            }
            if let Some(arr) = work.get_mut("problems").and_then(Value::as_array_mut) {
                arr.retain(|row| {
                    row.get("item")
                        .and_then(Value::as_str)
                        .is_some_and(|r| owned_refs.contains(r))
                });
            }
            work["workerScoped"] = json!(true);
            Ok(work)
        }
        "show" | "now" | "step" | "ask" | "wait" | "done" | "settle" => {
            if op == "settle" && raw_params.get("withdraw").and_then(Value::as_bool) != Some(true) {
                return Err(DomainStateError {
                    code: "forbidden",
                    message: "Worker threads can withdraw asks on their own attached item (`--withdraw`), not mark user tasks done (`--done`).".to_string(),
                });
            }
            let explicit_ref = text(raw_params, "item");
            let target = if let Some(ref raw_ref) = explicit_ref {
                let number = super::work::item_number_of(raw_ref).ok_or_else(|| {
                    DomainStateError::bad_request(format!(
                        "{raw_ref} is not a work item reference (use W<n>)."
                    ))
                })?;
                let item = items
                    .iter()
                    .find(|item| item.number == number && item.dropped_at.is_none())
                    .ok_or_else(|| DomainStateError::not_found(format!("No such item {raw_ref}.")))?;
                if !item.has_thread(&thread_key.0, &thread_key.1) {
                    return Err(DomainStateError {
                        code: "forbidden",
                        message: format!(
                            "A worker thread can only update its own attached work item(s); {raw_ref} belongs to another line of work."
                        ),
                    });
                }
                item.clone()
            } else {
                items
                    .iter()
                    .filter(|item| owns(item) && item.finished_at.is_none())
                    .max_by(|a, b| a.updated_at.cmp(&b.updated_at))
                    .or_else(|| {
                        items
                            .iter()
                            .filter(|item| owns(item))
                            .max_by(|a, b| a.updated_at.cmp(&b.updated_at))
                    })
                    .cloned()
                    .ok_or_else(|| {
                        DomainStateError::not_found(
                            "No work item is attached to this thread yet. Pass --item W<n> or report your update to your coordinator.",
                        )
                    })?
            };

            let target_ref = target.reference();
            let mut params = raw_params.clone();
            params.insert("projectId".into(), json!(coordinator.0));
            params.insert("sessionId".into(), json!(coordinator.1));
            params.insert("item".into(), json!(target_ref));
            params.remove("byUser");
            params.remove("setDown");
            params.remove("fromThread");
            params.remove("fromNeedsYou");
            params.remove("byThread");
            params.remove("screenTarget");
            if op == "ask" {
                params.insert(
                    "fromThread".into(),
                    json!(super::work::WorkThread {
                        server_id: String::new(),
                        project_id: thread_key.0.clone(),
                        session_id: thread_key.1.clone(),
                    }),
                );
            }
            if op == "done" {
                let no_page = raw_params.get("noPage").and_then(Value::as_bool) == Some(true);
                if !no_page && !super::digest::peek_thread_published_any_page(&thread_key) {
                    if let Some(page_title) = super::coming_pages::unshown_page_title_for_thread(
                        db,
                        &coordinator,
                        &thread_key,
                    ) {
                        return Err(DomainStateError::bad_request(format!(
                            "This thread still has an unshown Live page in In progress (\"{page_title}\"). Publish it first with `ghostex show <file.html>` (it routes straight to the user's Inbox), then run `item done` — or pass `--no-page` if this task is draft-only."
                        ).replace('\u{2014}', "-")));
                    }
                }
                params.insert(
                    "byThread".into(),
                    json!({
                        "projectId": thread_key.0,
                        "sessionId": thread_key.1,
                    }),
                );
            }
            let chat_tags = crate::session_chat_open_questions::asked_question_tags(
                &coordinator.0,
                &coordinator.1,
            );
            let ask_floor = crate::session_chat_open_questions::highest_question_tag(
                &coordinator.0,
                &coordinator.1,
            )
            .max(crate::session_needs_you::highest_tag(db, &coordinator));
            let (mut result, changed) = super::work::handle_work_request(
                db,
                &coordinator,
                &threads,
                &params,
                ask_floor,
                &chat_tags,
            )?;
            if changed {
                match op.as_str() {
                    "now" => {
                        let line = text(raw_params, "text").unwrap_or_default();
                        super::digest::record_coordinator_digest(
                            db,
                            &coordinator,
                            &format!("{target_ref} (\"{thread_title}\") now: {line}"),
                        );
                    }
                    "wait" => {
                        let on = text(raw_params, "on")
                            .or_else(|| text(raw_params, "until"))
                            .unwrap_or_default();
                        super::digest::record_coordinator_digest(
                            db,
                            &coordinator,
                            &format!("{target_ref} (\"{thread_title}\") moved to Waiting ({on})"),
                        );
                    }
                    "ask" => {
                        let holds = raw_params.get("holds").and_then(Value::as_bool) == Some(true);
                        let ask_text = text(raw_params, "text").unwrap_or_default();
                        let tag = result["asks"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter(|a| a["open"] == true)
                            .filter_map(|a| a["tag"].as_str())
                            .max_by_key(|t| t.trim_start_matches('Q').parse::<u64>().unwrap_or(0))
                            .unwrap_or_default()
                            .to_string();
                        super::digest::note_thread_ask_opened(
                            &thread_key,
                            &target_ref,
                            &tag,
                            &ask_text,
                            holds,
                        );
                        let bucket = if holds { "Blocked" } else { "Pings" };
                        super::digest::record_coordinator_digest(
                            db,
                            &coordinator,
                            &format!(
                                "Thread \"{thread_title}\" asked {tag} on {target_ref} ({bucket}): \"{ask_text}\""
                            ),
                        );
                    }
                    "settle" => {
                        let tag = text(raw_params, "ask").unwrap_or_default();
                        super::digest::record_coordinator_digest(
                            db,
                            &coordinator,
                            &format!(
                                "Thread \"{thread_title}\" withdrew {tag} on {target_ref}"
                            ),
                        );
                    }
                    "done" => {
                        let summary = text(raw_params, "text").unwrap_or_default();
                        let landed = result["landed"].as_str().unwrap_or("none").to_string();
                        let wake = raw_params.get("wake").and_then(Value::as_bool) == Some(true);
                        super::digest::note_thread_item_done(
                            &thread_key,
                            &target_ref,
                            &target.title,
                            &summary,
                            &landed,
                            wake,
                        );
                        super::digest::record_coordinator_digest(
                            db,
                            &coordinator,
                            &format!(
                                "{target_ref} \"{}\" marked done by \"{thread_title}\" ({landed}): {summary}",
                                target.title
                            ),
                        );
                    }
                    _ => {}
                }
            }
            result["workerScoped"] = json!(true);
            result["coordinatorProjectId"] = json!(coordinator.0);
            result["coordinatorSessionId"] = json!(coordinator.1);
            result["threadTitle"] = json!(thread_title);
            Ok(result)
        }
        other => Err(DomainStateError {
            code: "forbidden",
            message: format!(
                "Worker threads can only run list, show, now, step, ask (or ask --withdraw), wait, or done on their own attached item (not `{other}`)."
            ),
        }),
    }
}

/// Auto-attaches a newly started local or remote coordinator thread to `--item W<n>` or creates
/// (or reuses a matching `Later` item for) a fresh `moving` work item, linking `--link` / GitHub
/// issue & PR URLs, `--from` / newest unlinked `R<n>`, and optional `--parent`, `--target`, and
/// `--done-when`. Returns the resulting `W<n>` reference on success.
pub(super) fn auto_attach_thread_work_item(
    db: &Connection,
    coordinator: &SessionKey,
    remote_server_id: Option<&str>,
    thread_key: &SessionKey,
    thread_title: &str,
    task: &str,
    raw_params: &Map<String, Value>,
) -> Option<String> {
    let threads = super::panel::cached_thread_rows(coordinator);
    let existing = super::work::list_work_items(db, coordinator).ok()?;
    let mut links: Vec<String> = Vec::new();
    if let Some(arr) = raw_params.get("links").and_then(Value::as_array) {
        for v in arr {
            if let Some(s) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                if !links.iter().any(|k| k == s) {
                    links.push(s.to_string());
                }
            }
        }
    }
    for url in extract_brief_urls(task) {
        if !links.iter().any(|k| k == &url) {
            links.push(url);
        }
    }
    let parent_ref = text(raw_params, "parent");
    let target_val = text(raw_params, "target");
    let done_when_val = text(raw_params, "doneWhen");
    let put_thread = |p: &mut Map<String, Value>| {
        if let Some(srv) = remote_server_id.filter(|s| !s.trim().is_empty()) {
            p.insert("threadServerId".into(), json!(srv));
        }
        p.insert("threadProjectId".into(), json!(thread_key.0));
        p.insert("threadSessionId".into(), json!(thread_key.1));
    };
    let put_outcome = |p: &mut Map<String, Value>| {
        if let Some(ref parent) = parent_ref {
            p.insert("parent".into(), json!(parent));
        }
        if let Some(ref target) = target_val {
            p.insert("target".into(), json!(target));
        }
        if let Some(ref dw) = done_when_val {
            p.insert("doneWhen".into(), json!(dw));
        }
    };
    // Attach to an explicit `--item W<n>` when provided.
    if let Some(explicit_item) = text(raw_params, "item") {
        let mut p = Map::new();
        p.insert("op".into(), json!("edit"));
        p.insert("item".into(), json!(explicit_item));
        put_thread(&mut p);
        put_outcome(&mut p);
        if !links.is_empty() {
            p.insert("links".into(), json!(links));
        }
        if let Ok((edited, _)) =
            super::work::handle_work_request(db, coordinator, &threads, &p, 0, &Default::default())
        {
            return edited["ref"]
                .as_str()
                .map(str::to_string)
                .or(Some(explicit_item));
        }
    }
    // Already attached to an open item? Keep it.
    if let Some(found) = existing.iter().find(|item| {
        item.dropped_at.is_none()
            && item.finished_at.is_none()
            && match remote_server_id.filter(|s| !s.trim().is_empty()) {
                Some(srv) => item.threads.iter().any(|t| {
                    t.server_id.eq_ignore_ascii_case(srv)
                        && t.project_id == thread_key.0
                        && t.session_id == thread_key.1
                }),
                None => item.has_thread(&thread_key.0, &thread_key.1),
            }
    }) {
        return Some(found.reference());
    }
    // Otherwise create (or reuse a matching open Later item for) a `moving` work item titled
    // after the thread.
    let title = {
        let t = thread_title.trim();
        if t.is_empty() {
            let first = task
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or("Thread task");
            super::work::short_work_title(first.trim_start_matches('#').trim(), 72)
        } else {
            super::work::short_work_title(t, 72)
        }
    };
    let mut from_refs: Vec<String> = Vec::new();
    if let Some(raw_from) = raw_params.get("from") {
        match raw_from {
            Value::String(s) if !s.trim().is_empty() => from_refs.push(s.trim().to_string()),
            Value::Array(arr) => {
                for v in arr {
                    if let Some(s) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        from_refs.push(s.to_string());
                    }
                }
            }
            _ => {}
        }
    }
    // CDXC:Coordinators 2026-12-12 DECISION (Q1102 `smart-match-auto-close`, Q1104
    // `reuse-later-on-start`):
    // When `start-thread` has no explicit `--item W<n>`, check open threadless `Later` items for
    // a high-confidence match (shared GitHub issue/PR or strong title match) and reuse it instead
    // of minting a duplicate `W<n>` that leaves the older Later twin open forever.
    if let Some(matched_later) =
        super::later_hygiene::find_reusable_later_for_thread(&existing, &title, task, &links)
    {
        let matched_ref = matched_later.reference();
        let mut p = Map::new();
        p.insert("op".into(), json!("edit"));
        p.insert("item".into(), json!(matched_ref.clone()));
        put_thread(&mut p);
        put_outcome(&mut p);
        if !links.is_empty() {
            p.insert("links".into(), json!(links));
        }
        if let Ok((edited, _)) =
            super::work::handle_work_request(db, coordinator, &threads, &p, 0, &Default::default())
        {
            if !from_refs.is_empty() {
                let mut lp = Map::new();
                lp.insert("op".into(), json!("link"));
                lp.insert("item".into(), json!(matched_ref.clone()));
                lp.insert("from".into(), json!(from_refs));
                let _ = super::work::handle_work_request(
                    db,
                    coordinator,
                    &threads,
                    &lp,
                    0,
                    &Default::default(),
                );
            }
            return edited["ref"]
                .as_str()
                .map(str::to_string)
                .or(Some(matched_ref));
        }
    }
    if from_refs.is_empty() {
        let unlinked = super::work_requests::unlinked_user_requests(db, coordinator, &existing);
        if let Some(latest) = unlinked.last() {
            from_refs.push(latest.reference());
        }
    }
    let mut p = Map::new();
    p.insert("op".into(), json!("add"));
    p.insert("title".into(), json!(title));
    put_thread(&mut p);
    put_outcome(&mut p);
    if !links.is_empty() {
        p.insert("links".into(), json!(links));
    }
    if !from_refs.is_empty() {
        p.insert("from".into(), json!(from_refs));
    }
    match super::work::handle_work_request(db, coordinator, &threads, &p, 0, &Default::default()) {
        Ok((added, _)) => added["ref"].as_str().map(str::to_string),
        Err(_) => {
            // Retry without `from` if request lookup errored (e.g., stale ref).
            p.remove("from");
            super::work::handle_work_request(db, coordinator, &threads, &p, 0, &Default::default())
                .ok()
                .and_then(|(added, _)| added["ref"].as_str().map(str::to_string))
        }
    }
}

/// Extracts GitHub issue and pull-request URLs from a thread brief for automatic linking.
fn extract_brief_urls(task: &str) -> Vec<String> {
    let mut urls = Vec::new();
    for token in task.split_whitespace() {
        let cleaned = token.trim_matches(|c: char| {
            matches!(
                c,
                '(' | ')' | '[' | ']' | '<' | '>' | '"' | '\'' | ',' | '.' | ';' | '`'
            )
        });
        let Some(rest) = cleaned.strip_prefix("https://github.com/") else {
            continue;
        };
        let parts: Vec<&str> = rest.split('/').collect();
        if parts.len() >= 4
            && matches!(parts[2], "issues" | "pull")
            && parts[3]
                .split(['#', '?'])
                .next()
                .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
        {
            let num = parts[3].split(['#', '?']).next().unwrap_or_default();
            let canonical = format!(
                "https://github.com/{}/{}/{}/{num}",
                parts[0], parts[1], parts[2]
            );
            if !urls.iter().any(|u| u == &canonical) {
                urls.push(canonical);
            }
        }
    }
    urls.truncate(8);
    urls
}
