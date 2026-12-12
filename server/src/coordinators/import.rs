//! `ghostex coordinator import <from-coordinator-ref>`: takes over open work from a v1 (or other)
//! coordinator into a v2 coordinator without copying standing instructions, memory rules, playbook
//! overrides, or any "how to work" text.
//!
//! Moves:
//! - Open coming Live pages (`coordinator_coming_pages`, moved before work items so
//!   `prune_finished_coming_pages` does not drop them).
//! - Open work items (`coordinator_work_items`, reusing `work_requests::transfer_items_with_options`,
//!   plus a fallback for any unmigrated open legacy `coordinator_board_items` rows).
//! - Unresolved local & remote threads (working, waiting, unreported-finished, and item-attached
//!   sleeping threads by default; `--include-sleeping` adds remaining sleeping/reported-finished
//!   unresolved threads; `--skip-sleeping` skips sleeping threads; done/closed stay put).
//! - Standalone open `sessionNeedsYou` to-dos, inline transcript forms, and unseen non-suggestion
//!   status notes.
//! - Open Suggestion cards and reminder-type memory notes as **Later** work items (never memory).
//! - Pending / unread Live pages repointed in place (preserving `/visual/<id>`, drafts, scroll
//!   position, and `Q<n>` tags unless a tag collides on the destination, in which case asks, waits,
//!   to-dos, and page HTML remap together through one shared [`TransferTagState`]).

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};

use super::coming_pages::transfer_open_coming_pages;
use super::digest::record_coordinator_digest;
use super::panel::refresh_coordinator_panels;
use super::read_grants::clear_read_grants;
use super::records::{
    link_thread, list_threads_for, now_iso, read_coordinator, sql_error, CoordinatorRecord,
    SessionKey, STARTED_BY_COORDINATOR_KEY,
};
use super::remote_threads::{
    link_remote_thread, list_remote_threads_for, MovedRemoteThread, RemoteThreadKey,
};
use super::state::{
    classify_thread_session, thread_needs_user_approval, ThreadProgress, ThreadState,
};
use super::thread_shelves::keep_thread_under_coordinator;
use super::v2_rollout::is_coordinator_v2;
use super::work::{
    list_work_items, next_item_number, write_work_item, WorkEvent, WorkItem, WorkThread,
};
use super::work_requests::{list_archived_items, transfer_items_with_exclusions, TransferTagState};
use crate::domain::{DomainRepository, DomainStateError};
use crate::ids::create_global_session_ref;
use crate::presentation::{effective_lifecycle_state, project_session_title};
use crate::server::AppState;
use crate::session_needs_you::{NeedsYouItem, NeedsYouRecord, StatusNote};

pub const IMPORT_COORDINATOR_WORK_ENDPOINT: &str = "/api/importCoordinatorWork";

const MAX_DEST_OPEN_TODOS: usize = 100;
const MAX_DEST_UNSEEN_STATUSES: usize = 50;
const LATER_TITLE_MAX_CHARS: usize = 110;
const PLAYBOOKS_METADATA_KEY: &str = "coordinatorPlaybooks";

/// Options for importing a source coordinator's open work into a destination v2 coordinator.
#[derive(Clone, Debug, Default)]
pub struct ImportOptions {
    pub dry_run: bool,
    pub include_sleeping: bool,
    pub skip_sleeping: bool,
    pub no_page: bool,
    pub no_note: bool,
}

/// Optional short handover note delivered asynchronously to the old coordinator after DB writes.
#[derive(Clone, Debug)]
pub struct OldCoordinatorNote {
    pub source_key: SessionKey,
    pub source_running: bool,
    pub text: String,
    pub send_request_id: String,
}

#[derive(Clone, Debug)]
struct PlannedLaterItem {
    title: String,
    detail: String,
    source_kind: &'static str,
    source_label: String,
}

/// Executes (or previews, when `options.dry_run` is true) importing open work from `source_key`
/// into `dest_key`.
pub(crate) fn run_coordinator_import(
    state: &Arc<AppState>,
    db: &Connection,
    repository: &DomainRepository<'_>,
    source_key: &SessionKey,
    dest_key: &SessionKey,
    options: &ImportOptions,
) -> Result<(Value, Option<OldCoordinatorNote>, Vec<MovedRemoteThread>), DomainStateError> {
    if source_key == dest_key {
        return Err(DomainStateError::bad_request(
            "Source and destination coordinators are the same session.",
        ));
    }
    let source_coord = read_coordinator(db, &source_key.0, &source_key.1)?.ok_or_else(|| {
        DomainStateError::not_found(format!(
            "Source session {} is not a coordinator.",
            source_key.1
        ))
    })?;
    let _dest_coord = read_coordinator(db, &dest_key.0, &dest_key.1)?.ok_or_else(|| {
        DomainStateError::not_found(format!(
            "Destination session {} is not a coordinator.",
            dest_key.1
        ))
    })?;
    if !is_coordinator_v2(db, dest_key) {
        return Err(DomainStateError::bad_request(
            "Coordinator import targets a v2 coordinator; upgrade this coordinator to v2 first.",
        ));
    }
    let source_session = repository
        .get_session(&source_key.0, &source_key.1)?
        .ok_or_else(|| {
            DomainStateError::not_found(format!(
                "Source coordinator session {} does not exist.",
                source_key.1
            ))
        })?;
    let dest_session = repository
        .get_session(&dest_key.0, &dest_key.1)?
        .ok_or_else(|| {
            DomainStateError::not_found(format!(
                "Destination coordinator session {} does not exist.",
                dest_key.1
            ))
        })?;

    let server_id = state.metadata.server_id.as_str();
    let source_ref = create_global_session_ref(server_id, &source_key.0, &source_key.1);
    let dest_ref = create_global_session_ref(server_id, &dest_key.0, &dest_key.1);
    let source_title = session_display_title(&source_session, &source_key.1);
    let dest_title = session_display_title(&dest_session, &dest_key.1);
    let source_version = if is_coordinator_v2(db, source_key) {
        "v2"
    } else {
        "v1"
    };
    let now = now_iso();
    let root_dir = &state.paths.root_dir;
    let base_url = format!("http://127.0.0.1:{}", state.metadata.port);

    // Build shared Q-tag state from every tag already used on the destination so moved tags are
    // preserved verbatim when free and remapped consistently across asks, waits, to-dos, forms,
    // and Live pages when colliding.
    let mut tag_state = build_dest_tag_state(root_dir, db, dest_key)?;

    // Track normalized existing open work-item titles on destination so suggestions and reminder
    // notes stay idempotent across repeated runs, and filter out source Later items already
    // shipped on destination or superseded by a newer release (Q1104 `import-hygiene-and-r-remap`).
    let dest_all_items = list_work_items(db, dest_key)?;
    let dest_archived = list_archived_items(db, dest_key)?;
    let source_all_items = list_work_items(db, source_key)?;
    let mut existing_open_titles: HashSet<String> = dest_all_items
        .iter()
        .filter(|it| it.dropped_at.is_none() && it.finished_at.is_none() && it.status != "finished")
        .map(|it| normalize_title(&it.title))
        .collect();
    let mut skip_shipped_later_nums: HashSet<i64> = HashSet::new();
    let mut skipped_shipped_later: Vec<Value> = Vec::new();
    for cand in &source_all_items {
        if cand.dropped_at.is_some() || cand.finished_at.is_some() || cand.for_thread {
            continue;
        }
        if let Some(reason) = super::later_hygiene::already_shipped_reason_for_import(
            cand,
            &dest_all_items,
            &dest_archived,
            &source_all_items,
        ) {
            skip_shipped_later_nums.insert(cand.number);
            skipped_shipped_later.push(json!({
                "from": cand.reference(),
                "title": cand.title,
                "reason": reason,
            }));
            if !options.dry_run {
                let mut closed = cand.clone();
                closed.status = "finished".to_string();
                closed.finished_at = Some(now.clone());
                closed.user_seen_at = Some(now.clone());
                closed.waits.clear();
                closed.now = reason.clone();
                closed.record("auto-close", format!("Skipped on import: {reason}"), &now);
                let _ = write_work_item(db, source_key, &closed);
            }
        }
    }

    // 1. Move open coming Live pages FIRST so dropping source work items cannot cause
    //    `prune_finished_coming_pages` to discard pending pages.
    let moved_coming_pages = transfer_open_coming_pages(db, source_key, dest_key, options.dry_run)?;

    // 2. Transfer open work items (including finished items that still hold open asks, plus any
    //    `for_thread` pins holding open asks) via the shared `transfer_items_with_exclusions`.
    let transfer_outcome = transfer_items_with_exclusions(
        db,
        source_key,
        dest_key,
        &[],
        true,
        options.dry_run,
        &skip_shipped_later_nums,
        &mut tag_state,
        &now,
    )?;
    let mut moved_items = transfer_outcome.transferred;
    let mut attached_threads = transfer_outcome.attached_threads;
    for row in &moved_items {
        if let Some(t) = row.get("title").and_then(Value::as_str) {
            existing_open_titles.insert(normalize_title(t));
        }
    }

    // 2b. Ancient v1 fallback: migrate any unmigrated open `coordinator_board_items` row whose
    //     number does not exist in `coordinator_work_items`.
    let legacy_items = migrate_legacy_board_items(
        db,
        source_key,
        dest_key,
        options.dry_run,
        moved_items.len() as i64,
        &mut existing_open_titles,
        &mut attached_threads,
        &now,
    )?;
    moved_items.extend(legacy_items);

    // 2c. Skip any remaining unlinked open user requests on source so its `status` / `--check`
    //     shows nothing left over once the user moves on.
    let skipped_unlinked_requests = if !options.dry_run {
        db.execute(
            "UPDATE coordinator_user_requests SET skippedReason = ?3, skippedAt = ?4 \
             WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 AND skippedAt IS NULL",
            params![
                source_key.0,
                source_key.1,
                format!("Moved to {dest_title} ({dest_ref})"),
                now
            ],
        )
        .map_err(sql_error)?
    } else {
        db.query_row(
            "SELECT COUNT(*) FROM coordinator_user_requests \
             WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 AND skippedAt IS NULL",
            params![source_key.0, source_key.1],
            |row| row.get::<_, usize>(0),
        )
        .unwrap_or(0)
        .saturating_sub(transfer_outcome.request_map.len())
    };

    // 3. Relink qualifying local & remote threads.
    let mut moved_threads: Vec<Value> = Vec::new();
    let mut moved_approvals: Vec<Value> = Vec::new();
    let mut skipped_sleeping_threads: Vec<Value> = Vec::new();
    let mut left_resolved_or_closed_count: usize = 0;
    let mut warnings: Vec<String> = Vec::new();

    for thread in list_threads_for(db, &source_key.0, &source_key.1)? {
        if thread.is_resolved() {
            left_resolved_or_closed_count += 1;
            continue;
        }
        let t_session = repository.get_session(&thread.project_id, &thread.session_id)?;
        let state_kind =
            classify_thread_session(t_session.as_ref(), ThreadProgress::of(&thread), &now, false);
        let t_title = t_session
            .as_ref()
            .map(|s| session_display_title(s, &thread.session_id))
            .unwrap_or_else(|| thread.session_id.clone());
        let t_ref = create_global_session_ref(server_id, &thread.project_id, &thread.session_id);
        let is_attached = attached_threads.contains(&(
            String::new(),
            thread.project_id.clone(),
            thread.session_id.clone(),
        )) || attached_threads.contains(&(
            server_id.to_string(),
            thread.project_id.clone(),
            thread.session_id.clone(),
        ));
        let unreported_finished =
            state_kind == ThreadState::Finished && thread.reported_at.is_none();

        let should_move = match state_kind {
            ThreadState::Waiting | ThreadState::Working => true,
            ThreadState::Finished => unreported_finished || is_attached || options.include_sleeping,
            ThreadState::Sleeping => {
                if options.skip_sleeping {
                    false
                } else {
                    options.include_sleeping || is_attached
                }
            }
            ThreadState::Closed | ThreadState::Done => {
                left_resolved_or_closed_count += 1;
                continue;
            }
        };
        if !should_move {
            skipped_sleeping_threads.push(json!({
                "ref": t_ref,
                "sessionId": thread.session_id,
                "title": t_title,
                "state": thread_state_label(state_kind),
                "remote": false,
                "attachedToOpenItem": is_attached,
            }));
            continue;
        }
        let needs_approval = state_kind == ThreadState::Waiting
            && t_session.as_ref().is_some_and(thread_needs_user_approval);
        if !options.dry_run {
            link_thread(
                db,
                &thread.project_id,
                &thread.session_id,
                &dest_key.0,
                &dest_key.1,
                &thread.task,
            )?;
            let _ = clear_read_grants(db, &thread.project_id, &thread.session_id);
            let _ = db.execute(
                &format!(
                    "UPDATE sessions SET runtimeSettingsJson = json_set(runtimeSettingsJson, '$.{STARTED_BY_COORDINATOR_KEY}', json(?3)) \
                     WHERE projectId = ?1 AND sessionId = ?2 AND json_type(runtimeSettingsJson, '$.{STARTED_BY_COORDINATOR_KEY}') IS NOT NULL"
                ),
                params![
                    thread.project_id,
                    thread.session_id,
                    json!({
                        "coordinatorProjectId": dest_key.0,
                        "coordinatorSessionId": dest_key.1,
                    })
                    .to_string()
                ],
            );
            keep_thread_under_coordinator(
                repository,
                &thread.project_id,
                &thread.session_id,
                &now,
            )?;
        }
        if needs_approval {
            moved_approvals.push(json!({
                "threadRef": t_ref,
                "title": t_title,
                "state": "approval",
            }));
        }
        moved_threads.push(json!({
            "ref": t_ref,
            "sessionId": thread.session_id,
            "title": t_title,
            "state": thread_state_label(state_kind),
            "unreported": unreported_finished,
            "attachedToOpenItem": is_attached,
            "needsApproval": needs_approval,
            "remote": false,
        }));
    }

    let mut moved_remote_count = 0usize;
    let mut moved_remote_threads: Vec<MovedRemoteThread> = Vec::new();
    for remote in list_remote_threads_for(db, source_key)? {
        if remote.resolved_at.is_some() {
            left_resolved_or_closed_count += 1;
            continue;
        }
        let last_state = remote
            .last_state
            .as_deref()
            .unwrap_or("sleeping")
            .trim()
            .to_ascii_lowercase();
        let r_ref =
            create_global_session_ref(&remote.server_id, &remote.project_id, &remote.session_id);
        let r_title = if remote.title.trim().is_empty() {
            remote.session_id.clone()
        } else {
            remote.title.clone()
        };
        let is_attached = attached_threads.contains(&(
            remote.server_id.clone(),
            remote.project_id.clone(),
            remote.session_id.clone(),
        ));
        let unreported_finished = last_state == "finished" && remote.reported_at.is_none();
        let should_move = match last_state.as_str() {
            "working" | "waiting" => true,
            "finished" => unreported_finished || is_attached || options.include_sleeping,
            "sleeping" | "unreachable" => {
                if options.skip_sleeping {
                    false
                } else {
                    options.include_sleeping || is_attached
                }
            }
            "closed" | "done" => {
                left_resolved_or_closed_count += 1;
                continue;
            }
            _ => options.include_sleeping || is_attached,
        };
        if !should_move {
            skipped_sleeping_threads.push(json!({
                "ref": r_ref,
                "sessionId": remote.session_id,
                "serverId": remote.server_id,
                "title": r_title,
                "state": last_state,
                "remote": true,
                "attachedToOpenItem": is_attached,
            }));
            continue;
        }
        if !options.dry_run {
            let key: RemoteThreadKey = (
                remote.server_id.clone(),
                remote.project_id.clone(),
                remote.session_id.clone(),
            );
            link_remote_thread(db, &key, dest_key, &remote.task, &remote.title)?;
            moved_remote_threads.push(MovedRemoteThread {
                key,
                previous_coordinator: source_key.clone(),
                coordinator: dest_key.clone(),
            });
        }
        moved_remote_count += 1;
        moved_threads.push(json!({
            "ref": r_ref,
            "sessionId": remote.session_id,
            "serverId": remote.server_id,
            "title": r_title,
            "state": last_state,
            "unreported": unreported_finished,
            "attachedToOpenItem": is_attached,
            "needsApproval": last_state == "waiting",
            "remote": true,
        }));
    }
    if moved_remote_count > 0 && options.dry_run {
        warnings.push(format!(
            "Would move {moved_remote_count} remote thread(s); their remote computer's stored peer tag will be updated when reachable (offline peers keep {source_ref} until re-linked)."
        ));
    }

    // 4. Plan reminder-type memory notes (NEVER rules, NEVER copied into dest.memoryJson).
    let (reminder_plans, memory_rules_skipped) = classify_coordinator_memories(&source_coord);
    let skipped_policy = build_skipped_policy(db, &source_coord, source_key, memory_rules_skipped);

    // 5. Discover pending/unread Live pages and unanswered inline transcript forms on source.
    let source_removed: HashSet<String> =
        crate::session_chat_open_questions::read_removed_page_ids(db, &source_key.0, &source_key.1)
            .into_iter()
            .map(|id| id.to_ascii_lowercase())
            .collect();
    let source_retired: HashSet<String> =
        crate::visual_pages::read_retired_page_ids(db, &source_key.0, &source_key.1)
            .into_iter()
            .map(|id| id.to_ascii_lowercase())
            .collect();
    let source_resources =
        crate::session_chat_resources::read_entries(db, &source_key.0, &source_key.1);
    let source_open_ids: Vec<String> = source_session
        .pointer("/runtimeSettings/sessionChatOpenQuestions/ids")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();

    let (active_pages, superseded_page_ids) = discover_active_pages(
        root_dir,
        db,
        source_key,
        &source_removed,
        &source_retired,
        &source_resources,
        &source_open_ids,
    );
    let source_linked_ids =
        crate::session_chat_open_questions::read_linked_page_ids(db, &source_key.0, &source_key.1);

    // Reserve/remap page Q-tags through the shared `tag_state` so pages stay consistent with
    // transferred asks and waits (zero double-tagging).
    let mut moved_pages: Vec<Value> = Vec::new();
    let mut moved_page_ids: Vec<String> = Vec::new();
    for page in &active_pages {
        let raw_tags = crate::visual_pages::published_page_summary(
            root_dir,
            &page.id,
            &source_key.0,
            &source_key.1,
        )
        .map(|s| s.tags)
        .unwrap_or_else(|| {
            crate::visual_pages::stored_page(root_dir, &page.id)
                .and_then(|fp| crate::visual_pages::page_question_tags(&fp.html))
                .unwrap_or_default()
        });
        let mut page_remap: HashMap<String, String> = HashMap::new();
        let mut final_tags: Vec<String> = Vec::new();
        let mut retagged: Vec<Value> = Vec::new();
        for raw in &raw_tags {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(q_num) = TransferTagState::parse_q_number(trimmed) {
                let upper = format!("Q{q_num}");
                let assigned = tag_state.assign(&upper);
                if assigned != upper {
                    page_remap.insert(upper.clone(), assigned.clone());
                    retagged.push(json!({ "from": upper, "to": assigned }));
                }
                if !final_tags.iter().any(|t| t.eq_ignore_ascii_case(&assigned)) {
                    final_tags.push(assigned);
                }
            } else if !final_tags.iter().any(|t| t.eq_ignore_ascii_case(trimmed)) {
                final_tags.push(trimmed.to_string());
            }
        }
        let kind = if page.awaits_seen || final_tags.is_empty() {
            "status"
        } else {
            "questions"
        };
        let url = format!("{base_url}/visual/{}", page.id);
        if !options.dry_run {
            if !page_remap.is_empty() {
                if let Err(err) =
                    crate::visual_pages::rewrite_stored_page_tags(root_dir, &page.id, &page_remap)
                {
                    warnings.push(format!(
                        "Could not rewrite colliding tags on page \"{}\": {err}",
                        page.title
                    ));
                }
            }
            if let Err(err) = crate::visual_pages::repoint_page_session(
                root_dir,
                &page.id,
                &dest_ref,
                &source_ref,
            ) {
                warnings.push(format!(
                    "Could not repoint page \"{}\" ({}): {err}",
                    page.title, page.id
                ));
                continue;
            }
            // Move any cover-linked section pages tied to this page as well.
            for linked_id in &source_linked_ids {
                if let Some(lmeta) =
                    crate::visual_pages::read_import_page_record(root_dir, linked_id)
                {
                    if lmeta
                        .linked_from
                        .as_deref()
                        .is_some_and(|parent| parent.eq_ignore_ascii_case(&page.id))
                    {
                        let _ = crate::visual_pages::repoint_page_session(
                            root_dir,
                            linked_id,
                            &dest_ref,
                            &source_ref,
                        );
                        crate::session_chat_open_questions::note_linked_page(
                            state,
                            &dest_ref,
                            linked_id,
                            lmeta.awaits_seen,
                        );
                        let _ = crate::session_chat_open_questions::remove_without_refresh(
                            state,
                            db,
                            &source_key.0,
                            &source_key.1,
                            linked_id,
                        );
                        moved_page_ids.push(linked_id.clone());
                    }
                }
            }
            crate::session_chat_open_questions::note_published_page(state, db, dest_key, &page.id);
            let _ = crate::session_chat_open_questions::remove_without_refresh(
                state,
                db,
                &source_key.0,
                &source_key.1,
                &page.id,
            );
            moved_page_ids.push(page.id.clone());
        }
        moved_pages.push(json!({
            "id": page.id,
            "title": page.title,
            "url": url,
            "kind": kind,
            "awaitsSeen": page.awaits_seen,
            "tags": final_tags,
            "retagged": retagged,
            "replyToThread": page.reply_to_session_ref,
        }));
    }

    // Clear superseded earlier same-file copies on source so removing the newest copy cannot
    // resurrect an older duplicate back into the old coordinator's Inbox.
    if !options.dry_run {
        for sup_id in &superseded_page_ids {
            let _ = crate::session_chat_open_questions::remove_without_refresh(
                state,
                db,
                &source_key.0,
                &source_key.1,
                sup_id,
            );
            moved_page_ids.push(sup_id.clone());
        }
    }

    // Discover unanswered inline transcript forms (non-page entries in openQuestions/resources).
    let mut moved_forms: Vec<Value> = Vec::new();
    let mut form_todos_to_add: Vec<NeedsYouItem> = Vec::new();
    let mut form_ids_to_clear: Vec<String> = Vec::new();
    let mut seen_form_ids: HashSet<String> = HashSet::new();
    for entry in &source_resources {
        if entry.kind != "form" || entry.status != "waiting" {
            continue;
        }
        let lower = entry.id.to_ascii_lowercase();
        if source_removed.contains(&lower) || !seen_form_ids.insert(lower) {
            continue;
        }
        let all_tags: Vec<String> = entry.tags.iter().map(|t| tag_state.assign(t)).collect();
        let primary_tag = all_tags.first().cloned().unwrap_or_else(|| {
            tag_state.floor = tag_state.floor.saturating_add(1);
            format!("Q{}", tag_state.floor)
        });
        let title = if entry.title.trim().is_empty() {
            format!(
                "Open question from {source_title} ({})",
                all_tags.join(", ")
            )
        } else {
            entry.title.trim().to_string()
        };
        let detail = format!(
            "Moved from an open chat question form on \"{source_title}\" ({source_ref}). Tags: {}.",
            if all_tags.is_empty() {
                primary_tag.clone()
            } else {
                all_tags.join(", ")
            }
        );
        form_todos_to_add.push(NeedsYouItem {
            tag: primary_tag.clone(),
            title: title.clone(),
            detail,
            command: String::new(),
            answers: Vec::new(),
            recommended: String::new(),
            answer_details: Default::default(),
            asked_at: now.clone(),
            notified: false,
            snoozed_until: None,
            kind: "reminder".to_string(),
        });
        form_ids_to_clear.push(entry.id.clone());
        moved_forms.push(json!({
            "id": entry.id,
            "tag": primary_tag,
            "tags": all_tags,
            "title": title,
        }));
    }
    for oid in &source_open_ids {
        let lower = oid.to_ascii_lowercase();
        if is_hex_page_id(oid) || source_removed.contains(&lower) || seen_form_ids.contains(&lower)
        {
            continue;
        }
        seen_form_ids.insert(lower);
        form_ids_to_clear.push(oid.clone());
        let primary_tag = {
            tag_state.floor = tag_state.floor.saturating_add(1);
            format!("Q{}", tag_state.floor)
        };
        let title = format!("Open question form from {source_title}");
        form_todos_to_add.push(NeedsYouItem {
            tag: primary_tag.clone(),
            title: title.clone(),
            detail: format!(
                "Moved from an unanswered question block ({oid}) in \"{source_title}\" ({source_ref}). Read its chat if you need the original choices."
            ),
            command: String::new(),
            answers: Vec::new(),
            recommended: String::new(),
            answer_details: Default::default(),
            asked_at: now.clone(),
            notified: false,
            snoozed_until: None,
            kind: "reminder".to_string(),
        });
        moved_forms.push(json!({
            "id": oid,
            "tag": primary_tag,
            "tags": [primary_tag],
            "title": title,
        }));
    }

    // 6. Standalone open `sessionNeedsYou` to-dos, open Suggestion cards (-> Later work items),
    //    and non-suggestion unseen status notes (-> dest statuses).
    let mut moved_todos: Vec<Value> = Vec::new();
    let mut moved_statuses: Vec<Value> = Vec::new();
    let mut suggestion_plans: Vec<PlannedLaterItem> = Vec::new();
    let mut needs_you_source_changed: Option<NeedsYouRecord> = None;
    let mut needs_you_dest_changed: Option<NeedsYouRecord> = None;
    {
        let _lock = crate::session_needs_you::write_lock();
        let fresh_source = repository
            .get_session(&source_key.0, &source_key.1)?
            .unwrap_or_else(|| source_session.clone());
        let fresh_dest = repository
            .get_session(&dest_key.0, &dest_key.1)?
            .unwrap_or_else(|| dest_session.clone());
        let mut src_ny = NeedsYouRecord::of(&fresh_source);
        let mut dst_ny = NeedsYouRecord::of(&fresh_dest);
        let mut dst_open_titles: HashSet<String> = dst_ny
            .open
            .iter()
            .map(|it| normalize_title(&it.title))
            .collect();
        let mut dst_status_titles: HashSet<String> = dst_ny
            .statuses
            .iter()
            .filter(|st| st.seen_at.is_empty())
            .map(|st| normalize_title(&st.title))
            .collect();
        let mut src_dirty = false;
        let mut dst_dirty = false;

        // Open to-dos (`NeedsYouItem`)
        for mut item in src_ny.open.clone() {
            let norm = normalize_title(&item.title);
            let old_tag = item.tag.trim().to_ascii_uppercase();
            let new_tag = if old_tag.is_empty() {
                tag_state.floor = tag_state.floor.saturating_add(1);
                format!("Q{}", tag_state.floor)
            } else {
                tag_state.assign(&old_tag)
            };
            let remapped_from = (!old_tag.is_empty() && new_tag != old_tag).then_some(old_tag);
            if !dst_open_titles.contains(&norm) && dst_ny.open.len() < MAX_DEST_OPEN_TODOS {
                item.tag = new_tag.clone();
                dst_open_titles.insert(norm);
                dst_ny.open.push(item.clone());
                dst_dirty = true;
                moved_todos.push(json!({
                    "tag": new_tag,
                    "fromTag": remapped_from,
                    "title": item.title,
                    "kind": item.kind,
                    "answers": item.answers,
                }));
            }
            src_dirty = true;
        }
        if !src_ny.open.is_empty() {
            src_ny.open.clear();
        }

        // Inline forms materialized as reminder to-dos
        for form_item in form_todos_to_add {
            let norm = normalize_title(&form_item.title);
            if !dst_open_titles.contains(&norm) && dst_ny.open.len() < MAX_DEST_OPEN_TODOS {
                dst_open_titles.insert(norm);
                dst_ny.open.push(form_item);
                dst_dirty = true;
            }
        }

        // Unseen statuses: Suggestions -> Later work items; other unseen statuses -> dest statuses.
        let mut unseen_dest_count = dst_ny
            .statuses
            .iter()
            .filter(|st| st.seen_at.is_empty())
            .count();
        for st in &mut src_ny.statuses {
            if !st.seen_at.is_empty() {
                continue;
            }
            if st.is_suggestion() {
                suggestion_plans.extend(expand_suggestion_note(st, &source_title));
                st.seen_at = now.clone();
                src_dirty = true;
            } else {
                let norm = normalize_title(&st.title);
                if !dst_status_titles.contains(&norm)
                    && unseen_dest_count < MAX_DEST_UNSEEN_STATUSES
                {
                    dst_ny.status_last = dst_ny.status_last.saturating_add(1);
                    let new_id = format!("S{}", dst_ny.status_last);
                    let mut cloned = st.clone();
                    let old_id = cloned.id.clone();
                    cloned.id = new_id.clone();
                    cloned.seen_at.clear();
                    if let Some(old_w) = super::work::item_number_of(&cloned.item) {
                        if let Some(new_w) = transfer_outcome.num_map.get(&old_w) {
                            cloned.item = format!("W{new_w}");
                        }
                    }
                    dst_status_titles.insert(norm);
                    dst_ny.statuses.push(cloned);
                    unseen_dest_count += 1;
                    dst_dirty = true;
                    moved_statuses.push(json!({
                        "from": old_id,
                        "to": new_id,
                        "title": st.title,
                        "kind": st.kind,
                        "thread": st.thread,
                    }));
                }
                st.seen_at = now.clone();
                src_dirty = true;
            }
        }

        if tag_state.floor > dst_ny.last {
            dst_ny.last = tag_state.floor;
            dst_dirty = true;
        }

        if !options.dry_run {
            if src_dirty {
                crate::session_needs_you::write_record(db, &source_key.0, &source_key.1, &src_ny)?;
                needs_you_source_changed = Some(src_ny);
            }
            if dst_dirty {
                crate::session_needs_you::write_record(db, &dest_key.0, &dest_key.1, &dst_ny)?;
                needs_you_dest_changed = Some(dst_ny);
            }
        }
    }

    // 7. Create Later work items for open Suggestion cards and reminder-type memory notes.
    let mut next_later_num = if options.dry_run {
        next_item_number(db, dest_key)? + moved_items.len() as i64
    } else {
        next_item_number(db, dest_key)?
    };
    let mut moved_suggestions: Vec<Value> = Vec::new();
    let mut moved_reminders: Vec<Value> = Vec::new();

    for plan in suggestion_plans
        .into_iter()
        .chain(reminder_plans.into_iter())
    {
        let norm = normalize_title(&plan.title);
        if norm.is_empty() || existing_open_titles.contains(&norm) {
            continue;
        }
        existing_open_titles.insert(norm);
        let num = next_later_num;
        next_later_num += 1;
        let w_ref = format!("W{num}");
        if !options.dry_run {
            let item = WorkItem {
                number: num,
                title: plan.title.clone(),
                status: "later".to_string(),
                // CDXC:Coordinators 2026-12-12 DECISION (Q1104 `separate-reminders`):
                // Reminder-type memories import with `reason = "reminder"` so they never trigger
                // the 3-day bug-backlog nag.
                reason: if plan.source_kind == "reminder" {
                    "reminder".to_string()
                } else {
                    "backlog".to_string()
                },
                now: plan.detail.clone(),
                history: vec![WorkEvent {
                    at: now.clone(),
                    kind: "import".to_string(),
                    text: format!(
                        "Imported {} from {} ({})",
                        plan.source_kind, source_title, plan.source_label
                    ),
                    status: "later".to_string(),
                }],
                created_at: now.clone(),
                updated_at: now.clone(),
                ..WorkItem::default()
            };
            write_work_item(db, dest_key, &item)?;
        }
        let row = json!({
            "to": w_ref,
            "title": plan.title,
            "detail": plan.detail,
            "from": plan.source_label,
        });
        if plan.source_kind == "suggestion" {
            moved_suggestions.push(row);
        } else {
            moved_reminders.push(row);
        }
    }

    // Clear moved inline form ids & withdraw moved resource entries on source.
    if !options.dry_run {
        for fid in &form_ids_to_clear {
            let _ = crate::session_chat_open_questions::remove_without_refresh(
                state,
                db,
                &source_key.0,
                &source_key.1,
                fid,
            );
        }
        crate::session_chat_open_questions::forget_published_pages(
            state,
            db,
            source_key,
            &moved_page_ids,
        );
        let mut withdraw_ids = moved_page_ids;
        withdraw_ids.extend(form_ids_to_clear);

        if let Some(ref rec) = needs_you_source_changed {
            crate::session_needs_you::notify_changed(
                state,
                db,
                repository,
                &source_key.0,
                &source_key.1,
                rec,
            );
        }
        if let Some(ref rec) = needs_you_dest_changed {
            crate::session_needs_you::notify_changed(
                state,
                db,
                repository,
                &dest_key.0,
                &dest_key.1,
                rec,
            );
        }
        crate::session_chat_open_questions::refresh(state, &source_key.0, &source_key.1, None);
        crate::session_chat_open_questions::refresh(state, &dest_key.0, &dest_key.1, None);
        crate::session_chat_resources::mark_entries_withdrawn(
            db,
            &source_key.0,
            &source_key.1,
            &withdraw_ids,
        );
        crate::session_chat_resources::mark_changed();
        for (pid, sid) in refresh_coordinator_panels(db, repository) {
            crate::server::republish_session_chat(state, &pid, &sid);
            let _ = crate::server::schedule_presentation_session_delta(
                state, db, repository, &pid, &sid,
            );
        }
    }

    let total_moved = moved_items.len()
        + moved_threads.len()
        + moved_todos.len()
        + moved_forms.len()
        + moved_pages.len()
        + moved_coming_pages.len()
        + moved_suggestions.len()
        + moved_reminders.len()
        + moved_statuses.len();

    let counts = json!({
        "workItems": moved_items.len(),
        "threads": moved_threads.len(),
        "approvals": moved_approvals.len(),
        "todos": moved_todos.len(),
        "forms": moved_forms.len(),
        "pages": moved_pages.len(),
        "comingPages": moved_coming_pages.len(),
        "suggestions": moved_suggestions.len(),
        "reminders": moved_reminders.len(),
        "statuses": moved_statuses.len(),
        "requestsCopied": transfer_outcome.request_map.len(),
        "unlinkedRequestsSkipped": skipped_unlinked_requests,
        "skippedShippedLater": skipped_shipped_later.len(),
        "skippedSleepingThreads": skipped_sleeping_threads.len(),
        "leftResolvedOrClosedThreads": left_resolved_or_closed_count,
        "totalMoved": total_moved,
    });

    // 8. Build and publish a single v2 summary Live page on destination unless dry-run / --no-page
    //    / nothing moved.
    let mut summary_page: Option<Value> = None;
    if !options.dry_run && !options.no_page && total_moved > 0 {
        let page_title = format!("Imported open work from {source_title}");
        let raw_html = render_import_summary_html(
            &page_title,
            &source_title,
            &source_ref,
            source_version,
            &moved_items,
            &moved_threads,
            &moved_approvals,
            &moved_todos,
            &moved_forms,
            &moved_pages,
            &moved_coming_pages,
            &moved_suggestions,
            &moved_reminders,
            &moved_statuses,
            &skipped_sleeping_threads,
            left_resolved_or_closed_count,
            &skipped_policy,
            &warnings,
        );
        match crate::visual_pages::prepare_page(&raw_html, Path::new("/")) {
            Ok(prepared) => match crate::visual_pages::publish_page(
                state,
                &page_title,
                &prepared.html,
                Some(&dest_ref),
                None,
                true,
            ) {
                Ok(page_id) => {
                    let url = format!("{base_url}/visual/{page_id}");
                    summary_page = Some(json!({
                        "id": page_id,
                        "title": page_title,
                        "url": url,
                    }));
                }
                Err(err) => warnings.push(format!("Could not publish summary Live page: {err:?}")),
            },
            Err(err) => warnings.push(format!("Could not prepare summary Live page: {err}")),
        }
    }

    // 9. Prepare short handover note for the old coordinator (sent after dropping `db`).
    let old_note = if !options.dry_run && !options.no_note && total_moved > 0 {
        let mut parts = Vec::new();
        if !moved_items.is_empty() {
            parts.push(plural(moved_items.len(), "work item"));
        }
        if !moved_threads.is_empty() {
            parts.push(plural(moved_threads.len(), "thread"));
        }
        if !moved_todos.is_empty() || !moved_forms.is_empty() {
            parts.push(plural(moved_todos.len() + moved_forms.len(), "open ping"));
        }
        if !moved_pages.is_empty() {
            parts.push(plural(moved_pages.len(), "Live page"));
        }
        if !moved_coming_pages.is_empty() {
            parts.push(plural(moved_coming_pages.len(), "coming page"));
        }
        if !moved_suggestions.is_empty() {
            parts.push(plural(moved_suggestions.len(), "suggestion"));
        }
        if !moved_reminders.is_empty() {
            parts.push(plural(moved_reminders.len(), "reminder"));
        }
        let summary_bits = parts.join(", ");
        let tail = if skipped_sleeping_threads.is_empty() {
            "Nothing open remains here; this coordinator can be closed safely."
        } else {
            "No active work remains here (only unattached sleeping threads were left behind)."
        };
        let note_text = format!(
            "Ghostex coordinator handover: your open work ({summary_bits}) moved to \"{dest_title}\" ({dest_ref}). {tail} Standing instructions, memory rules and playbook overrides were not copied. No action needed."
        );
        let source_running = effective_lifecycle_state(&source_session) == "running";
        Some(OldCoordinatorNote {
            source_key: source_key.clone(),
            source_running,
            text: note_text,
            send_request_id: format!("coordinator-import-{}-{}-{}", source_key.1, dest_key.1, now),
        })
    } else {
        None
    };

    let result = json!({
        "dryRun": options.dry_run,
        "from": {
            "projectId": source_key.0,
            "sessionId": source_key.1,
            "globalRef": source_ref,
            "title": source_title,
            "version": source_version,
        },
        "to": {
            "projectId": dest_key.0,
            "sessionId": dest_key.1,
            "globalRef": dest_ref,
            "title": dest_title,
        },
        "counts": counts,
        "workItems": moved_items,
        "threads": moved_threads,
        "approvals": moved_approvals,
        "todos": moved_todos,
        "forms": moved_forms,
        "pages": moved_pages,
        "comingPages": moved_coming_pages,
        "suggestions": moved_suggestions,
        "reminders": moved_reminders,
        "statuses": moved_statuses,
        "skippedSleepingThreads": skipped_sleeping_threads,
        "skippedAlreadyShippedLater": skipped_shipped_later,
        "skippedPolicy": skipped_policy,
        "tagRemaps": tag_state.remap,
        "summaryPage": summary_page,
        "warnings": warnings,
        "oldCoordinatorNotified": if options.dry_run || options.no_note || total_moved == 0 {
            "skipped"
        } else {
            "pending"
        },
    });
    Ok((result, old_note, moved_remote_threads))
}

/// Delivers the post-import handover note to the source coordinator without failing the import if
/// the old coordinator is sleeping, stopped, or headless (falls back to passive digest).
pub(crate) async fn deliver_old_coordinator_note(
    state: &Arc<AppState>,
    note: OldCoordinatorNote,
) -> &'static str {
    if note.source_running {
        let sent = crate::server::send_to_coordinator(
            state,
            &note.source_key,
            &note.text,
            &note.send_request_id,
        )
        .await;
        if sent.is_ok() {
            return "sent";
        }
    }
    let state_clone = state.clone();
    let key = note.source_key;
    let text = note.text;
    let saved = tokio::task::spawn_blocking(move || {
        crate::storage::open_gxserver_database(&state_clone.paths)
            .ok()
            .map(|db| record_coordinator_digest(&db, &key, &text))
            .is_some()
    })
    .await
    .unwrap_or(false);
    if saved {
        "digest"
    } else {
        "skipped"
    }
}

fn session_display_title(session: &Value, fallback: &str) -> String {
    let projected = project_session_title(session);
    projected
        .get("title")
        .and_then(Value::as_str)
        .or_else(|| session.get("title").and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| fallback.to_string())
}

fn thread_state_label(state: ThreadState) -> &'static str {
    match state {
        ThreadState::Waiting => "waiting",
        ThreadState::Working => "working",
        ThreadState::Finished => "finished",
        ThreadState::Sleeping => "sleeping",
        ThreadState::Closed => "closed",
        ThreadState::Done => "done",
    }
}

fn normalize_title(raw: &str) -> String {
    raw.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .trim_end_matches(['.', ':', ';'])
        .to_ascii_lowercase()
}

fn is_hex_page_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

fn build_dest_tag_state(
    root_dir: &Path,
    db: &Connection,
    dest_key: &SessionKey,
) -> Result<TransferTagState, DomainStateError> {
    let mut state = TransferTagState::default();
    let mut add = |raw: &str| {
        if let Some(num) = TransferTagState::parse_q_number(raw) {
            state.taken.insert(format!("Q{num}"));
            state.floor = state.floor.max(num);
        }
    };
    for item in list_work_items(db, dest_key)? {
        for ask in &item.asks {
            add(&ask.tag);
        }
    }
    for tag in crate::session_needs_you::todo_tags(db, dest_key) {
        add(&tag);
    }
    for tag in crate::session_chat_open_questions::asked_question_tags(&dest_key.0, &dest_key.1)
        .into_keys()
    {
        add(&tag);
    }
    for tag in
        crate::session_chat_open_questions::published_page_tags(root_dir, db, dest_key).into_keys()
    {
        add(&tag);
    }
    state.floor = state
        .floor
        .max(crate::session_needs_you::highest_tag(db, dest_key));
    Ok(state)
}

/// Discovers active (unanswered, unretired, unremoved) Live pages owned by `source_key` from the
/// union of `sessionChatPublishedPages`, `sessionChatOpenQuestions.ids`, and waiting entries in
/// `session_chat_resources`, deduplicating by id and keeping only the newest copy per `sourcePath`.
fn discover_active_pages(
    root_dir: &Path,
    db: &Connection,
    source_key: &SessionKey,
    source_removed: &HashSet<String>,
    source_retired: &HashSet<String>,
    source_resources: &[ghostex_gx_chat_core::questions::resource_index::ResourceEntry],
    source_open_ids: &[String],
) -> (Vec<crate::visual_pages::ImportPageRecord>, Vec<String>) {
    let mut candidate_ids: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut push_id = |id: &str| {
        let trimmed = id.trim();
        if !is_hex_page_id(trimmed) {
            return;
        }
        let lower = trimmed.to_ascii_lowercase();
        if source_removed.contains(&lower) || source_retired.contains(&lower) {
            return;
        }
        if seen.insert(lower) {
            candidate_ids.push(trimmed.to_string());
        }
    };
    for id in crate::session_chat_open_questions::read_published_page_ids(
        db,
        &source_key.0,
        &source_key.1,
    ) {
        push_id(&id);
    }
    for id in source_open_ids {
        push_id(id);
    }
    for entry in source_resources {
        if entry.kind == "page" && entry.status == "waiting" {
            push_id(&entry.id);
        }
    }

    let mut records: Vec<crate::visual_pages::ImportPageRecord> = Vec::new();
    for id in candidate_ids {
        let Some(rec) = crate::visual_pages::read_import_page_record(root_dir, &id) else {
            continue;
        };
        if rec.answered || rec.retired {
            continue;
        }
        if rec.linked_from.is_some() {
            // Cover-linked section pages ride along with their parent cover page.
            continue;
        }
        if !rec.session_ref.is_empty() {
            let (pid, sid) =
                crate::agent_hooks::probing::parse_global_session_ref(&rec.session_ref);
            if pid.as_deref() != Some(source_key.0.as_str())
                || sid.as_deref() != Some(source_key.1.as_str())
            {
                continue;
            }
        }
        records.push(rec);
    }

    // Sort oldest -> newest, then drop superseded earlier copies sharing the same `sourcePath`.
    records.sort_by(|a, b| {
        a.created_at
            .cmp(&b.created_at)
            .then_with(|| a.id.cmp(&b.id))
    });
    let mut newest_by_source: HashMap<String, usize> = HashMap::new();
    for (idx, rec) in records.iter().enumerate() {
        if let Some(ref sp) = rec.source_path {
            newest_by_source.insert(crate::visual_pages::source_key_of(sp), idx);
        }
    }
    let mut kept = Vec::new();
    let mut superseded = Vec::new();
    for (idx, rec) in records.into_iter().enumerate() {
        let is_newest = match rec.source_path.as_deref() {
            Some(sp) => newest_by_source.get(&crate::visual_pages::source_key_of(sp)) == Some(&idx),
            None => true,
        };
        if is_newest {
            kept.push(rec);
        } else {
            superseded.push(rec.id);
        }
    }
    (kept, superseded)
}

/// Conservative classifier distinguishing reminder-type memory notes (deferred ideas/tasks the user
/// asked to revisit later) from standing rules, preferences, and "how to work" instructions.
pub fn is_reminder_memory_note(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    const EXPLICIT_PREFIXES: &[&str] = &[
        "reminder for the user:",
        "reminder for user:",
        "reminder:",
        "remind the user:",
        "remind the user ",
        "remind me:",
        "remind me ",
        "todo:",
        "to-do:",
        "to do:",
        "follow up:",
        "follow-up:",
        "revisit later:",
        "decide later:",
        "deferred:",
        "deferred task:",
        "later idea:",
        "later:",
    ];
    if EXPLICIT_PREFIXES.iter().any(|p| lower.starts_with(p)) {
        return true;
    }
    const RULE_PREFIXES: &[&str] = &[
        "never ",
        "always ",
        "don't ",
        "do not ",
        "rules ",
        "rule:",
        "user rule",
        "my pm rules",
        "briefs:",
        "handovers:",
        "bullets:",
        "agent choice",
        "only the orchestrator",
        "only the coordinator",
        "before pushing",
        "after every ",
        "self-heal:",
        "usage windows",
        "lasting notes",
        "outside contributors",
        "smoke tests",
        "worker threads ",
        "thread models:",
        "commit message",
    ];
    if RULE_PREFIXES.iter().any(|p| lower.starts_with(p)) {
        return false;
    }
    const REMINDER_PHRASES: &[&str] = &[
        "remind me later",
        "remind the user later",
        "asked to be reminded",
        "ask me again later",
        "check back later",
        "revisit this later",
    ];
    REMINDER_PHRASES.iter().any(|p| lower.contains(p))
}

fn reminder_title_from_note(raw: &str) -> String {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    const STRIP_PREFIXES: &[&str] = &[
        "reminder for the user:",
        "reminder for user:",
        "reminder:",
        "remind the user:",
        "remind the user to ",
        "remind me:",
        "remind me to ",
        "todo:",
        "to-do:",
        "to do:",
        "follow up:",
        "follow-up:",
        "revisit later:",
        "deferred task:",
        "deferred:",
        "later idea:",
        "later:",
    ];
    let mut body = trimmed;
    for prefix in STRIP_PREFIXES {
        if lower.starts_with(prefix) {
            body = trimmed[prefix.len()..].trim();
            break;
        }
    }
    // Prefer the leading clause before a long parenthetical when building the short title; full
    // verbatim text stays on the work item's `now` line so nothing is lost.
    let head = body
        .split_once(" (")
        .map(|(before, _)| before.trim())
        .filter(|before| before.chars().count() >= 16)
        .unwrap_or(body)
        .trim_end_matches(['.', ';', ':'])
        .trim();
    let capitalized = capitalize_first(head);
    clip_chars(&capitalized, LATER_TITLE_MAX_CHARS)
}

fn capitalize_first(s: &str) -> String {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let mut out = String::with_capacity(s.len());
    for ch in first.to_uppercase() {
        out.push(ch);
    }
    out.push_str(chars.as_str());
    out
}

fn clip_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut clipped: String = s.chars().take(max.saturating_sub(1)).collect();
    if let Some(space) = clipped.rfind(' ') {
        if space > max / 2 {
            clipped.truncate(space);
        }
    }
    clipped = clipped.trim_end_matches([' ', ',', ';', ':']).to_string();
    clipped.push('…');
    clipped
}

fn classify_coordinator_memories(source: &CoordinatorRecord) -> (Vec<PlannedLaterItem>, usize) {
    let mut reminders = Vec::new();
    let mut rules_skipped = 0usize;
    for (idx, note) in source.memory.iter().enumerate() {
        if is_reminder_memory_note(&note.text) {
            let title = reminder_title_from_note(&note.text);
            if !title.is_empty() {
                reminders.push(PlannedLaterItem {
                    title,
                    detail: note.text.trim().to_string(),
                    source_kind: "reminder",
                    source_label: format!("memory #{}", idx + 1),
                });
                continue;
            }
        }
        rules_skipped += 1;
    }
    (reminders, rules_skipped)
}

/// Turns an open Suggestion `StatusNote` into one or more Later work-item plans. When Ghostex
/// bundled multiple suggestions into one `"Suggestion: X and N more"` card whose detail lines are
/// all `- **Title:** body`, each bullet becomes its own clean Later item.
fn expand_suggestion_note(note: &StatusNote, source_title: &str) -> Vec<PlannedLaterItem> {
    let title_lower = note.title.trim().to_ascii_lowercase();
    let is_grouped = title_lower.contains(" and ") && title_lower.ends_with(" more");
    if is_grouped && !note.detail.trim().is_empty() {
        let lines: Vec<&str> = note
            .detail
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect();
        let parsed: Vec<(String, String)> = lines
            .iter()
            .filter_map(|line| parse_bold_bullet(line))
            .collect();
        if !parsed.is_empty() && parsed.len() == lines.len() {
            return parsed
                .into_iter()
                .map(|(sub_title, sub_body)| PlannedLaterItem {
                    title: clip_chars(&capitalize_first(&sub_title), LATER_TITLE_MAX_CHARS),
                    detail: if sub_body.is_empty() {
                        format!("Imported suggestion from {source_title} ({}).", note.id)
                    } else {
                        sub_body
                    },
                    source_kind: "suggestion",
                    source_label: note.id.clone(),
                })
                .collect();
        }
    }
    let clean_title = strip_suggestion_prefix(&note.title);
    let detail = if note.detail.trim().is_empty() {
        format!("Imported suggestion from {source_title} ({}).", note.id)
    } else {
        note.detail.trim().to_string()
    };
    vec![PlannedLaterItem {
        title: clip_chars(&capitalize_first(clean_title), LATER_TITLE_MAX_CHARS),
        detail,
        source_kind: "suggestion",
        source_label: note.id.clone(),
    }]
}

fn strip_suggestion_prefix(title: &str) -> &str {
    let trimmed = title.trim();
    if trimmed.len() >= 11 && trimmed[..11].eq_ignore_ascii_case("suggestion:") {
        trimmed[11..].trim()
    } else {
        trimmed
    }
}

fn parse_bold_bullet(line: &str) -> Option<(String, String)> {
    let rest = line
        .strip_prefix("- **")
        .or_else(|| line.strip_prefix("* **"))?;
    let end = rest.find("**")?;
    let head = rest[..end].trim().trim_end_matches(':').trim();
    if head.is_empty() {
        return None;
    }
    let tail = rest[end + 2..]
        .trim_start()
        .strip_prefix(':')
        .unwrap_or(rest[end + 2..].trim_start())
        .trim();
    Some((head.to_string(), tail.to_string()))
}

fn build_skipped_policy(
    db: &Connection,
    source: &CoordinatorRecord,
    source_key: &SessionKey,
    memory_rules_skipped: usize,
) -> Value {
    let raw_playbooks: Option<String> = db
        .query_row(
            "SELECT value FROM metadata WHERE key = ?1",
            params![PLAYBOOKS_METADATA_KEY],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten();
    let parsed_pb: Value = raw_playbooks
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_else(|| json!({}));
    let global_overrides_chars = parsed_pb
        .pointer("/overrides/text")
        .and_then(Value::as_str)
        .map(|s| s.trim().chars().count())
        .unwrap_or(0);
    let global_section_overrides = parsed_pb
        .get("sectionOverrides")
        .and_then(Value::as_object)
        .map(Map::len)
        .unwrap_or(0);
    let project_section_overrides = parsed_pb
        .pointer(&format!("/projectSectionOverrides/{}", source_key.0))
        .and_then(Value::as_object)
        .map(Map::len)
        .unwrap_or(0);
    let legacy_copy_present = parsed_pb
        .pointer(&format!("/projects/{}/text", source_key.0))
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty())
        || parsed_pb
            .pointer("/all/text")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty());

    json!({
        "goalSkipped": !source.goal.trim().is_empty(),
        "instructionsCharsSkipped": source.instructions.trim().chars().count(),
        "memoryRulesSkipped": memory_rules_skipped,
        "playbookOverridesCharsSkipped": global_overrides_chars,
        "sectionOverridesSkipped": global_section_overrides + project_section_overrides,
        "legacyPlaybookCopySkipped": legacy_copy_present,
    })
}

/// Fallback for ancient v1 databases that still contain open `coordinator_board_items` rows not
/// present in `coordinator_work_items`.
#[allow(clippy::too_many_arguments)]
fn migrate_legacy_board_items(
    db: &Connection,
    source_key: &SessionKey,
    dest_key: &SessionKey,
    dry_run: bool,
    dry_run_offset: i64,
    existing_open_titles: &mut HashSet<String>,
    attached_threads: &mut HashSet<(String, String, String)>,
    now: &str,
) -> Result<Vec<Value>, DomainStateError> {
    let mut stmt = match db.prepare(
        "SELECT itemNumber, title, boardGroup, note, link, release, untested, tag, \
                threadServerId, threadProjectId, threadSessionId, createdAt \
         FROM coordinator_board_items \
         WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 \
           AND doneAt IS NULL AND removedAt IS NULL \
           AND itemNumber NOT IN ( \
             SELECT itemNumber FROM coordinator_work_items \
             WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 \
           ) \
         ORDER BY itemNumber",
    ) {
        Ok(s) => s,
        Err(_) => return Ok(Vec::new()),
    };
    #[allow(clippy::type_complexity)]
    let rows: Vec<(
        i64,
        String,
        String,
        String,
        String,
        String,
        i64,
        String,
        String,
        String,
        String,
        String,
    )> = stmt
        .query_map(params![source_key.0, source_key.1], |row| {
            Ok((
                row.get(0)?,
                row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                row.get::<_, Option<String>>(2)?.unwrap_or_default(),
                row.get::<_, Option<String>>(3)?.unwrap_or_default(),
                row.get::<_, Option<String>>(4)?.unwrap_or_default(),
                row.get::<_, Option<String>>(5)?.unwrap_or_default(),
                row.get::<_, Option<i64>>(6)?.unwrap_or(0),
                row.get::<_, Option<String>>(7)?.unwrap_or_default(),
                row.get::<_, Option<String>>(8)?.unwrap_or_default(),
                row.get::<_, Option<String>>(9)?.unwrap_or_default(),
                row.get::<_, Option<String>>(10)?.unwrap_or_default(),
                row.get::<_, Option<String>>(11)?.unwrap_or_default(),
            ))
        })
        .map_err(sql_error)?
        .filter_map(Result::ok)
        .collect();
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let mut next_num = if dry_run {
        next_item_number(db, dest_key)? + dry_run_offset
    } else {
        next_item_number(db, dest_key)?
    };
    let mut out = Vec::new();
    for (old_num, title, group, note, link, release, untested, tag, tsrv, tpid, tsid, created_at) in
        rows
    {
        let title_trimmed = title.trim();
        if title_trimmed.is_empty() {
            continue;
        }
        let norm = normalize_title(title_trimmed);
        if existing_open_titles.contains(&norm) {
            continue;
        }
        existing_open_titles.insert(norm);
        let (status, reason) = match group.trim().to_ascii_lowercase().as_str() {
            "in-progress" | "moving" => ("moving", ""),
            "on-hold" | "waiting" => ("waiting", ""),
            "blocked" => ("blocked", ""),
            "needs-you" | "needs" => ("needs", ""),
            "next" => ("later", "next"),
            "held" => ("later", "held"),
            "parked" => ("later", "parked"),
            _ => ("later", "backlog"),
        };
        let mut threads = Vec::new();
        if !tpid.trim().is_empty() && !tsid.trim().is_empty() {
            attached_threads.insert((tsrv.clone(), tpid.clone(), tsid.clone()));
            threads.push(WorkThread {
                server_id: tsrv,
                project_id: tpid,
                session_id: tsid.clone(),
            });
        }
        let links = if link.trim().is_empty() {
            Vec::new()
        } else {
            vec![link.trim().to_string()]
        };
        let new_num = next_num;
        next_num += 1;
        let new_ref = format!("W{new_num}");
        if !dry_run {
            let item = WorkItem {
                number: new_num,
                title: title_trimmed.to_string(),
                status: status.to_string(),
                reason: reason.to_string(),
                now: note.trim().to_string(),
                link: link.trim().to_string(),
                links: links.clone(),
                release,
                untested: untested != 0,
                tag,
                threads,
                history: vec![WorkEvent {
                    at: now.to_string(),
                    kind: "transfer".to_string(),
                    text: format!(
                        "Imported legacy board card B{old_num} from {}",
                        source_key.1
                    ),
                    status: status.to_string(),
                }],
                created_at: if created_at.is_empty() {
                    now.to_string()
                } else {
                    created_at
                },
                updated_at: now.to_string(),
                ..WorkItem::default()
            };
            write_work_item(db, dest_key, &item)?;
            db.execute(
                "UPDATE coordinator_board_items SET removedAt = ?4, updatedAt = ?4 \
                 WHERE coordinatorProjectId = ?1 AND coordinatorSessionId = ?2 AND itemNumber = ?3",
                params![source_key.0, source_key.1, old_num, now],
            )
            .map_err(sql_error)?;
        }
        out.push(json!({
            "from": format!("B{old_num}"),
            "to": new_ref,
            "title": title_trimmed,
            "status": status,
            "requests": 0,
            "steps": 0,
            "links": links.len(),
            "linkUrls": links,
            "asks": [],
            "threads": if tsid.is_empty() { Vec::<String>::new() } else { vec![tsid] },
            "legacyBoard": true,
        }));
    }
    Ok(out)
}

fn plural(n: usize, singular: &str) -> String {
    if n == 1 {
        format!("1 {singular}")
    } else {
        format!("{n} {singular}s")
    }
}

fn esc_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn is_safe_href(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("file://")
}

#[allow(clippy::too_many_arguments)]
fn render_import_summary_html(
    page_title: &str,
    source_title: &str,
    source_ref: &str,
    source_version: &str,
    work_items: &[Value],
    threads: &[Value],
    approvals: &[Value],
    todos: &[Value],
    forms: &[Value],
    pages: &[Value],
    coming_pages: &[Value],
    suggestions: &[Value],
    reminders: &[Value],
    statuses: &[Value],
    skipped_sleeping: &[Value],
    left_resolved_or_closed: usize,
    skipped_policy: &Value,
    warnings: &[String],
) -> String {
    let mut chips = Vec::new();
    if !work_items.is_empty() {
        chips.push(plural(work_items.len(), "work item"));
    }
    if !threads.is_empty() {
        chips.push(plural(threads.len(), "thread"));
    }
    if !approvals.is_empty() {
        chips.push(plural(approvals.len(), "approval"));
    }
    let ping_count = todos.len() + forms.len();
    if ping_count > 0 {
        chips.push(plural(ping_count, "open ping"));
    }
    if !pages.is_empty() {
        chips.push(plural(pages.len(), "Live page"));
    }
    if !coming_pages.is_empty() {
        chips.push(plural(coming_pages.len(), "coming page"));
    }
    if !suggestions.is_empty() {
        chips.push(plural(suggestions.len(), "suggestion"));
    }
    if !reminders.is_empty() {
        chips.push(plural(reminders.len(), "reminder"));
    }
    chips.push("0 rules copied".to_string());

    let mut sections = String::new();

    if !work_items.is_empty() {
        sections.push_str(&format!(
            "  <section class=\"imp-sec\">\n    <h2>Work items ({})</h2>\n    <ul class=\"imp-list\">\n",
            work_items.len()
        ));
        for item in work_items {
            let to = item["to"].as_str().unwrap_or("");
            let from = item["from"].as_str().unwrap_or("");
            let title = item["title"].as_str().unwrap_or("");
            let status = item["status"].as_str().unwrap_or("");
            let mut meta_parts = vec![format!("{to} (was {from})"), status.to_string()];
            if let Some(asks) = item["asks"].as_array().filter(|a| !a.is_empty()) {
                let tags: Vec<String> = asks
                    .iter()
                    .filter_map(|a| {
                        let t = a["tag"].as_str()?;
                        match a["fromTag"].as_str() {
                            Some(old) => Some(format!("{t} (was {old})")),
                            None => Some(t.to_string()),
                        }
                    })
                    .collect();
                if !tags.is_empty() {
                    meta_parts.push(format!("asks: {}", tags.join(", ")));
                }
            }
            let links_html = item["linkUrls"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(|u| {
                            if is_safe_href(u) {
                                format!(
                                    " <a href=\"{}\" target=\"_blank\" rel=\"noopener\">{}</a>",
                                    esc_html(u),
                                    esc_html(u)
                                )
                            } else {
                                format!(" <code>{}</code>", esc_html(u))
                            }
                        })
                        .collect::<String>()
                })
                .unwrap_or_default();
            sections.push_str(&format!(
                "      <li><b>{}</b> <span class=\"imp-meta\">{}</span>{}</li>\n",
                esc_html(title),
                esc_html(&meta_parts.join(" · ")),
                links_html,
            ));
        }
        sections.push_str("    </ul>\n  </section>\n");
    }

    if !threads.is_empty() {
        sections.push_str(&format!(
            "  <section class=\"imp-sec\">\n    <h2>Threads relinked ({})</h2>\n    <ul class=\"imp-list\">\n",
            threads.len()
        ));
        for th in threads {
            let title = th["title"].as_str().unwrap_or("");
            let tref = th["ref"].as_str().unwrap_or("");
            let st = th["state"].as_str().unwrap_or("");
            let mut extra = vec![st.to_string()];
            if th["remote"].as_bool() == Some(true) {
                extra.push("remote".to_string());
            }
            if th["unreported"].as_bool() == Some(true) {
                extra.push("unreported".to_string());
            }
            if th["needsApproval"].as_bool() == Some(true) {
                extra.push("waiting on approval".to_string());
            }
            sections.push_str(&format!(
                "      <li><b>{}</b> <span class=\"imp-meta\">{} · <code>{}</code></span></li>\n",
                esc_html(title),
                esc_html(&extra.join(" · ")),
                esc_html(tref),
            ));
        }
        sections.push_str("    </ul>\n  </section>\n");
    }

    if !todos.is_empty() || !forms.is_empty() {
        sections.push_str(&format!(
            "  <section class=\"imp-sec\">\n    <h2>Open asks and pings ({})</h2>\n    <ul class=\"imp-list\">\n",
            todos.len() + forms.len()
        ));
        for td in todos {
            let tag = td["tag"].as_str().unwrap_or("");
            let title = td["title"].as_str().unwrap_or("");
            let label = match td["fromTag"].as_str() {
                Some(old) => format!("{tag} (was {old})"),
                None => tag.to_string(),
            };
            sections.push_str(&format!(
                "      <li><b>{}</b> <span class=\"imp-meta\">{}</span></li>\n",
                esc_html(title),
                esc_html(&label),
            ));
        }
        for form in forms {
            let tag = form["tag"].as_str().unwrap_or("");
            let title = form["title"].as_str().unwrap_or("");
            sections.push_str(&format!(
                "      <li><b>{}</b> <span class=\"imp-meta\">{} · inline form</span></li>\n",
                esc_html(title),
                esc_html(tag),
            ));
        }
        sections.push_str("    </ul>\n  </section>\n");
    }

    if !pages.is_empty() || !coming_pages.is_empty() {
        sections.push_str(&format!(
            "  <section class=\"imp-sec\">\n    <h2>Live pages ({})</h2>\n    <ul class=\"imp-list\">\n",
            pages.len() + coming_pages.len()
        ));
        for pg in pages {
            let title = pg["title"].as_str().unwrap_or("");
            let url = pg["url"].as_str().unwrap_or("");
            let kind = pg["kind"].as_str().unwrap_or("status");
            let mut tags_label = if kind == "questions" {
                let tags: Vec<&str> = pg["tags"]
                    .as_array()
                    .map(|a| a.iter().filter_map(Value::as_str).collect())
                    .unwrap_or_default();
                if tags.is_empty() {
                    "question page".to_string()
                } else {
                    format!("questions: {}", tags.join(", "))
                }
            } else {
                "unread status".to_string()
            };
            if let Some(remapped) = pg["retagged"].as_array().filter(|r| !r.is_empty()) {
                let pairs: Vec<String> = remapped
                    .iter()
                    .filter_map(|r| {
                        Some(format!("{} -> {}", r["from"].as_str()?, r["to"].as_str()?))
                    })
                    .collect();
                if !pairs.is_empty() {
                    tags_label.push_str(&format!(" · retagged {}", pairs.join(", ")));
                }
            }
            sections.push_str(&format!(
                "      <li><a href=\"{}\">{}</a> <span class=\"imp-meta\">{}</span></li>\n",
                esc_html(url),
                esc_html(title),
                esc_html(&tags_label),
            ));
        }
        for cp in coming_pages {
            let title = cp["title"].as_str().unwrap_or("");
            sections.push_str(&format!(
                "      <li><b>{}</b> <span class=\"imp-meta\">coming page · moved to In progress</span></li>\n",
                esc_html(title),
            ));
        }
        sections.push_str("    </ul>\n  </section>\n");
    }

    if !suggestions.is_empty() {
        sections.push_str(&format!(
            "  <section class=\"imp-sec\">\n    <h2>Suggestions added to Later ({})</h2>\n    <ul class=\"imp-list\">\n",
            suggestions.len()
        ));
        for sg in suggestions {
            let to = sg["to"].as_str().unwrap_or("");
            let from = sg["from"].as_str().unwrap_or("");
            let title = sg["title"].as_str().unwrap_or("");
            let detail = sg["detail"].as_str().unwrap_or("");
            sections.push_str(&format!(
                "      <li><b>{}</b> <span class=\"imp-meta\">{} · from {}</span><div class=\"imp-detail\">{}</div></li>\n",
                esc_html(title),
                esc_html(to),
                esc_html(from),
                esc_html(detail),
            ));
        }
        sections.push_str("    </ul>\n  </section>\n");
    }

    if !reminders.is_empty() {
        sections.push_str(&format!(
            "  <section class=\"imp-sec\">\n    <h2>Reminders added to Later ({})</h2>\n    <ul class=\"imp-list\">\n",
            reminders.len()
        ));
        for rm in reminders {
            let to = rm["to"].as_str().unwrap_or("");
            let from = rm["from"].as_str().unwrap_or("");
            let title = rm["title"].as_str().unwrap_or("");
            let detail = rm["detail"].as_str().unwrap_or("");
            sections.push_str(&format!(
                "      <li><b>{}</b> <span class=\"imp-meta\">{} · from {}</span><div class=\"imp-detail\">{}</div></li>\n",
                esc_html(title),
                esc_html(to),
                esc_html(from),
                esc_html(detail),
            ));
        }
        sections.push_str("    </ul>\n  </section>\n");
    }

    if !statuses.is_empty() {
        sections.push_str(&format!(
            "  <section class=\"imp-sec\">\n    <h2>Unread statuses moved ({})</h2>\n    <ul class=\"imp-list\">\n",
            statuses.len()
        ));
        for st in statuses {
            let to = st["to"].as_str().unwrap_or("");
            let title = st["title"].as_str().unwrap_or("");
            sections.push_str(&format!(
                "      <li><b>{}</b> <span class=\"imp-meta\">{}</span></li>\n",
                esc_html(title),
                esc_html(to),
            ));
        }
        sections.push_str("    </ul>\n  </section>\n");
    }

    // Left behind (never copied)
    let instr_chars = skipped_policy["instructionsCharsSkipped"]
        .as_u64()
        .unwrap_or(0);
    let rules_skipped = skipped_policy["memoryRulesSkipped"].as_u64().unwrap_or(0);
    let pb_chars = skipped_policy["playbookOverridesCharsSkipped"]
        .as_u64()
        .unwrap_or(0);
    let sec_overrides = skipped_policy["sectionOverridesSkipped"]
        .as_u64()
        .unwrap_or(0);
    let goal_skipped = skipped_policy["goalSkipped"].as_bool().unwrap_or(false);
    let mut left_lines = vec![
        format!("Standing instructions: skipped ({instr_chars} chars)"),
        format!("Memory rules: skipped ({rules_skipped} notes)"),
        format!(
            "Playbook overrides: skipped ({pb_chars} chars, {sec_overrides} section overrides)"
        ),
    ];
    if goal_skipped {
        left_lines.push("Coordinator goal: skipped".to_string());
    }
    if left_resolved_or_closed > 0 {
        left_lines.push(format!(
            "Resolved or closed threads left on {}: {}",
            source_title, left_resolved_or_closed
        ));
    }
    if !skipped_sleeping.is_empty() {
        left_lines.push(format!(
            "Unattached sleeping threads left on {}: {} (re-run with --include-sleeping to move them too)",
            source_title,
            skipped_sleeping.len()
        ));
    }
    sections.push_str("  <section class=\"imp-sec imp-muted-sec\">\n    <h2>Not copied</h2>\n    <ul class=\"imp-list\">\n");
    for line in &left_lines {
        sections.push_str(&format!("      <li>{}</li>\n", esc_html(line)));
    }
    sections.push_str("    </ul>\n  </section>\n");

    if !warnings.is_empty() {
        sections.push_str(
            "  <section class=\"imp-sec\">\n    <h2>Notes</h2>\n    <ul class=\"imp-list\">\n",
        );
        for w in warnings {
            sections.push_str(&format!("      <li>{}</li>\n", esc_html(w)));
        }
        sections.push_str("    </ul>\n  </section>\n");
    }

    let chips_html: String = chips
        .iter()
        .map(|c| format!("<span class=\"gx-chip\">{}</span>", esc_html(c)))
        .collect();

    format!(
        "<!doctype html>
<html lang=\"en\">
<head>
<meta charset=\"utf-8\">
<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">
<meta name=\"ghostex-page\" content=\"v2\">
<meta name=\"generator\" content=\"ghostex-coordinator-import\">
<title>{title}</title>
<style>
  .imp-sec {{ border-top: 1px solid var(--gx-line); padding-top: 14px; margin-top: 16px; }}
  .imp-sec h2 {{ font-size: 15px; margin: 0 0 8px; color: var(--gx-fg); }}
  .imp-list {{ margin: 0; padding-left: 20px; }}
  .imp-list li + li {{ margin-top: 6px; }}
  .imp-meta {{ color: var(--gx-muted); font-size: 12.5px; margin-left: 4px; }}
  .imp-detail {{ color: var(--gx-muted); font-size: 13px; margin-top: 2px; white-space: pre-wrap; }}
  .imp-muted-sec li {{ color: var(--gx-muted); }}
</style>
</head>
<body>
<gx-page>
  <header>
    <span class=\"gx-eyebrow\">Coordinator import</span>
    <h1>{title}</h1>
    <p class=\"gx-lede\">Moved open work from {src_title} ({src_ref}, Coordinator {src_ver}). Instructions, memory rules and playbook overrides were left behind.</p>
    <div class=\"gx-chips\">{chips_html}</div>
  </header>
{sections}</gx-page>
</body>
</html>
",
        title = esc_html(page_title),
        src_title = esc_html(source_title),
        src_ref = esc_html(source_ref),
        src_ver = esc_html(source_version),
    )
}
