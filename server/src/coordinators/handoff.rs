//! Resumable, verifiable handoffs with structured transfer receipts, retry deduplication, and
//! safe successor preparation for coordinators, Chiefs, and GBots (GitHub #1604).
//!
//! CDXC:Coordinators 2026-12-13 WHY:
//! GitHub #1604 showed three recurring handoff failures: (1) replacements started as v1 and then
//! switched address again on v2 upgrade, (2) sleeping/parked/remote threads, reminders, queued
//! messages, and selected owner notes either vanished silently or duplicated on retry, and (3)
//! old owners were silenced or closed before the successor verified receipt. This module provides
//! a resumable state machine (`preview -> prepare -> transfer -> ack -> commit`, plus `resume`)
//! backed by `role_handoffs` and `handoff_imported_items`, updating `role_addresses` only on
//! commit once the successor is ready and acknowledged.

use std::collections::HashSet;
use std::sync::Arc;

use axum::http::StatusCode;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::compaction_policy::compaction_handoff_status;
use super::digest::transfer_coordinator_digests;
use super::import::{
    deliver_old_coordinator_note, run_coordinator_import, run_coordinator_import_in_transaction,
    ImportOptions, ImportPostCommit, OldCoordinatorNote,
};
use super::main_coordinator::{hand_over_main_coordinator, main_coordinator_of};
use super::panel::refresh_coordinator_panels;
use super::records::{
    now_iso, read_coordinator, write_coordinator, CoordinatorRecord, SessionKey,
    STARTED_BY_COORDINATOR_KEY,
};
use super::remote_threads::{list_remote_threads_for, MovedRemoteThread};
use super::role_addresses::{
    read_role_by_id, repoint_roles_for_handoff, resolve_role_query, roles_pointing_at_target,
};
use super::v2_rollout::{
    coordinator_idle_state, is_coordinator_v2, read_store as read_rollout_store, stamp_coordinator,
    write_store as write_rollout_store, CoordinatorVersion,
};
use super::versions::latest_release;
use crate::domain::{read_domain_rpc_params, DomainRepository, DomainStateError};
use crate::ids::create_global_session_ref;
use crate::presentation::effective_lifecycle_state;
use crate::protocol::rpc_success;
use crate::security::{Principal, SessionRole};
use crate::server::{domain_error_response, routed_json, AppState, RoutedResponse};
use crate::storage::open_gxserver_database;

pub const ROLE_HANDOFF_ENDPOINT: &str = "/api/roleHandoff";

/// One entry in a structured handoff transfer receipt.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ReceiptEntry {
    pub kind: String,
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    pub reason: String,
    pub owner: String,
    pub recoverable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_ref: Option<String>,
}

/// Structured handoff receipt accounting for every discovered item with explicit owner and reason.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferReceipt {
    pub moved: Vec<ReceiptEntry>,
    pub already_owned: Vec<ReceiptEntry>,
    pub skipped: Vec<ReceiptEntry>,
    pub blocked: Vec<ReceiptEntry>,
}

impl TransferReceipt {
    pub fn summary_counts(&self) -> Value {
        json!({
            "moved": self.moved.len(),
            "alreadyOwned": self.already_owned.len(),
            "skipped": self.skipped.len(),
            "blocked": self.blocked.len(),
        })
    }

    pub fn to_json(&self) -> Value {
        json!({
            "counts": self.summary_counts(),
            "moved": self.moved,
            "alreadyOwned": self.already_owned,
            "skipped": self.skipped,
            "blocked": self.blocked,
        })
    }
}

/// Persisted row in `role_handoffs`.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoleHandoffRecord {
    pub handoff_id: String,
    pub role_id: Option<String>,
    pub role_kind: String,
    pub source_server_id: String,
    pub source_project_id: String,
    pub source_session_id: String,
    pub source_global_ref: String,
    pub target_server_id: Option<String>,
    pub target_project_id: Option<String>,
    pub target_session_id: Option<String>,
    pub target_global_ref: Option<String>,
    pub state: String,
    pub options_json: Value,
    pub receipt_json: Value,
    pub unresolved_count: usize,
    pub acknowledged_at: Option<String>,
    pub acknowledged_by: Option<String>,
    pub committed_at: Option<String>,
    pub created_by: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl RoleHandoffRecord {
    pub fn to_json(&self) -> Value {
        json!({
            "handoffId": self.handoff_id,
            "roleId": self.role_id,
            "roleKind": self.role_kind,
            "source": {
                "serverId": self.source_server_id,
                "projectId": self.source_project_id,
                "sessionId": self.source_session_id,
                "globalRef": self.source_global_ref,
            },
            "target": self.target_session_id.as_ref().map(|sid| json!({
                "serverId": self.target_server_id.clone().unwrap_or_else(|| self.source_server_id.clone()),
                "projectId": self.target_project_id.clone().unwrap_or_default(),
                "sessionId": sid,
                "globalRef": self.target_global_ref.clone().unwrap_or_default(),
            })),
            "state": self.state,
            "options": self.options_json,
            "receipt": self.receipt_json,
            "unresolvedCount": self.unresolved_count,
            "acknowledgedAt": self.acknowledged_at,
            "acknowledgedBy": self.acknowledged_by,
            "committedAt": self.committed_at,
            "createdBy": self.created_by,
            "createdAt": self.created_at,
            "updatedAt": self.updated_at,
        })
    }
}

fn sql_error(err: rusqlite::Error) -> DomainStateError {
    DomainStateError {
        code: "internalError",
        message: format!("SQLite role handoff error: {err}"),
    }
}

fn forbidden(message: impl Into<String>) -> DomainStateError {
    DomainStateError {
        code: "forbidden",
        message: message.into(),
    }
}

/// Stable SHA-256 hex fingerprint used by `handoff_imported_items` for retry deduplication.
pub fn handoff_item_fingerprint(parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for (idx, part) in parts.iter().enumerate() {
        if idx > 0 {
            hasher.update(b"\x1f");
        }
        hasher.update(part.trim().to_ascii_lowercase().as_bytes());
    }
    hex::encode(hasher.finalize())
}

/// Looks up whether `(source, target, kind, fingerprint)` was already transferred in an earlier
/// import or handoff run, returning its recorded `targetRef`.
pub fn find_imported_item(
    db: &Connection,
    source_key: &SessionKey,
    target_key: &SessionKey,
    item_kind: &str,
    fingerprint: &str,
) -> Option<String> {
    db.query_row(
        "SELECT targetRef FROM handoff_imported_items \
         WHERE sourceProjectId = ?1 AND sourceSessionId = ?2 \
           AND targetProjectId = ?3 AND targetSessionId = ?4 \
           AND itemKind = ?5 AND sourceFingerprint = ?6",
        params![
            source_key.0,
            source_key.1,
            target_key.0,
            target_key.1,
            item_kind,
            fingerprint
        ],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
}

/// Records an imported item so subsequent retries report `alreadyOwned` instead of duplicating.
pub fn record_imported_item(
    db: &Connection,
    source_key: &SessionKey,
    target_key: &SessionKey,
    item_kind: &str,
    fingerprint: &str,
    target_ref: &str,
    handoff_id: Option<&str>,
) -> Result<(), DomainStateError> {
    db.execute(
        "INSERT INTO handoff_imported_items ( \
            sourceProjectId, sourceSessionId, targetProjectId, targetSessionId, \
            itemKind, sourceFingerprint, targetRef, handoffId, importedAt \
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) \
         ON CONFLICT(sourceProjectId, sourceSessionId, targetProjectId, targetSessionId, itemKind, sourceFingerprint) \
         DO UPDATE SET targetRef = excluded.targetRef, handoffId = COALESCE(excluded.handoffId, handoff_imported_items.handoffId)",
        params![
            source_key.0,
            source_key.1,
            target_key.0,
            target_key.1,
            item_kind,
            fingerprint,
            target_ref,
            handoff_id,
            now_iso(),
        ],
    ).map_err(sql_error)?;
    Ok(())
}

/// Outcome of transferring pending scheduled reminders (`agent_reminders`).
#[derive(Default)]
pub(super) struct ScheduledRemindersTransfer {
    pub moved_rows: Vec<Value>,
    pub receipt_entries: TransferReceipt,
}

/// Moves pending scheduled self-reminders (`agent_reminders`) from `source_key` to `dest_key`
/// with deduplication and receipt accounting when `options.transfer_pending` is true.
pub(super) fn transfer_scheduled_reminders(
    db: &Connection,
    dest_session: &Value,
    source_key: &SessionKey,
    dest_key: &SessionKey,
    dest_ref: &str,
    options: &ImportOptions,
) -> Result<ScheduledRemindersTransfer, DomainStateError> {
    let mut receipt = TransferReceipt::default();
    let mut moved_rows = Vec::new();
    let now = now_iso();
    let hid = options.handoff_id.as_deref();
    let dest_agent_id = dest_session
        .get("agentId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let dest_agent_session_id = dest_session
        .get("agentSessionId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let mut stmt = db
        .prepare(
            "SELECT reminderId, number, message, dueAt FROM agent_reminders \
             WHERE projectId = ?1 AND sessionId = ?2 AND status = 'pending' \
             ORDER BY dueAt ASC, number ASC",
        )
        .map_err(sql_error)?;
    let rows: Vec<(String, i64, String, String)> = stmt
        .query_map(params![source_key.0, source_key.1], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .map_err(sql_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(sql_error)?;
    for (reminder_id, number, message, due_at) in rows {
        let tag = format!("rem-{number}");
        let fp = handoff_item_fingerprint(&["agent_reminder", &reminder_id]);
        if let Some(existing) =
            find_imported_item(db, source_key, dest_key, "scheduled_reminder", &fp)
        {
            receipt.already_owned.push(ReceiptEntry {
                kind: "scheduledReminder".to_string(),
                id: tag,
                title: message,
                state: Some("pending".to_string()),
                reason: "alreadyTransferred".to_string(),
                owner: dest_ref.to_string(),
                recoverable: false,
                target_ref: Some(existing),
            });
            continue;
        }
        if !options.dry_run {
            db.execute(
                "UPDATE agent_reminders \
                 SET projectId = ?1, sessionId = ?2, agentId = ?3, agentSessionId = ?4, updatedAt = ?5 \
                 WHERE reminderId = ?6",
                params![
                    dest_key.0,
                    dest_key.1,
                    dest_agent_id,
                    dest_agent_session_id,
                    now,
                    reminder_id
                ],
            )
            .map_err(sql_error)?;
            record_imported_item(
                db,
                source_key,
                dest_key,
                "scheduled_reminder",
                &fp,
                &reminder_id,
                hid,
            )?;
        }
        moved_rows.push(json!({
            "id": reminder_id,
            "number": number,
            "tag": tag,
            "message": message,
            "dueAt": due_at,
        }));
        receipt.moved.push(ReceiptEntry {
            kind: "scheduledReminder".to_string(),
            id: tag,
            title: format!("{message} (due {due_at})"),
            state: Some("pending".to_string()),
            reason: "movedPendingReminder".to_string(),
            owner: dest_ref.to_string(),
            recoverable: true,
            target_ref: Some(reminder_id),
        });
    }
    Ok(ScheduledRemindersTransfer {
        moved_rows,
        receipt_entries: receipt,
    })
}

/// Records pending scheduled reminders and pending delivery items (`agent_reminders`,
/// `delayed_sends`, `session_chat_queued_prompts`) that remain on `source_key` when
/// `options.transfer_pending` is false, so the receipt never silently omits them (GitHub #2798).
pub(super) fn record_skipped_pending_deliveries(
    db: &Connection,
    source_key: &SessionKey,
    source_ref: &str,
    receipt: &mut TransferReceipt,
) -> Result<Vec<Value>, DomainStateError> {
    let mut skipped_scheduled_reminders = Vec::new();
    {
        let mut rem_stmt = db
            .prepare(
                "SELECT reminderId, number, message, dueAt FROM agent_reminders \
                 WHERE projectId = ?1 AND sessionId = ?2 AND status = 'pending' \
                 ORDER BY dueAt ASC, number ASC",
            )
            .map_err(sql_error)?;
        let rem_rows = rem_stmt
            .query_map(params![source_key.0, source_key.1], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })
            .map_err(sql_error)?;
        for row in rem_rows {
            let (reminder_id, number, message, due_at) = row.map_err(sql_error)?;
            let tag = format!("rem-{number}");
            skipped_scheduled_reminders.push(json!({
                "id": reminder_id,
                "number": number,
                "tag": tag,
                "message": message,
                "dueAt": due_at,
                "reason": "requiresOwnerOrUpgrade",
            }));
            receipt.skipped.push(ReceiptEntry {
                kind: "scheduledReminder".to_string(),
                id: tag,
                title: format!("{message} (due {due_at})"),
                state: Some("pending".to_string()),
                reason: "requiresOwnerOrUpgrade".to_string(),
                owner: source_ref.to_string(),
                recoverable: true,
                target_ref: None,
            });
        }
    }
    let mut stmt = db
        .prepare(
            "SELECT 'delayedSend', trigger, state, '' FROM delayed_sends \
             WHERE projectId = ?1 AND sessionId = ?2 AND state IN ('armed', 'firing') \
             UNION ALL \
             SELECT 'queuedPrompt', promptId, state, text FROM session_chat_queued_prompts \
             WHERE projectId = ?1 AND sessionId = ?2 AND state IN ('queued', 'sending')",
        )
        .map_err(sql_error)?;
    let rows = stmt
        .query_map(params![source_key.0, source_key.1], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        })
        .map_err(sql_error)?;
    for row in rows {
        let (kind, id, state, text) = row.map_err(sql_error)?;
        let preview: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let title = if preview.is_empty() {
            "Pending delivery left on old coordinator".to_string()
        } else {
            preview.chars().take(90).collect()
        };
        receipt.skipped.push(ReceiptEntry {
            kind,
            id,
            title,
            state: Some(state),
            reason: "requiresOwnerOrUpgrade".to_string(),
            owner: source_ref.to_string(),
            recoverable: true,
            target_ref: None,
        });
    }
    Ok(skipped_scheduled_reminders)
}

/// Outcome of transferring supplementary coordinator artifacts (armed delayed sends, queued
/// prompts, passive digests, held `--with-next` notes, and explicitly selected owner-approved
/// memory notes).
#[derive(Default)]
pub struct ExtraTransferOutcome {
    pub delayed_sends_moved: usize,
    pub queued_prompts_moved: usize,
    /// Queued suggestions were among them, so both chats' Inboxes changed as well.
    pub queued_suggestions_moved: bool,
    pub digest_lines_moved: usize,
    pub unlinked_pages_moved: usize,
    pub held_with_next_moved: usize,
    pub selected_notes_moved: usize,
    pub repoint_secret_requests: bool,
    pub receipt_entries: TransferReceipt,
}

/// Moves supplementary pending items from `source_key` to `dest_key` with full dedupe and receipt
/// accounting (safe for both `dry_run = true` and `dry_run = false`).
pub(crate) fn transfer_supplementary_handoff_state(
    db: &Connection,
    source_coord: &CoordinatorRecord,
    source_key: &SessionKey,
    dest_key: &SessionKey,
    source_ref: &str,
    dest_ref: &str,
    options: &ImportOptions,
) -> Result<ExtraTransferOutcome, DomainStateError> {
    let mut receipt = TransferReceipt::default();
    let delayed_sends_moved = 0usize;
    let mut queued_prompts_moved = 0usize;
    let mut queued_suggestions_moved = false;
    let mut held_with_next_moved = 0usize;
    let mut selected_notes_moved = 0usize;
    let now = now_iso();
    let hid = options.handoff_id.as_deref();

    // A delayed send reads the chat's current composer at fire time. Moving
    // only the timer would send the successor's draft and drop the watched
    // session. Leave both together until the owner settles the send.
    let mut deliveries = db.prepare(
        "SELECT 'delayedSend',trigger,state FROM delayed_sends WHERE projectId=?1 AND sessionId=?2 AND state IN ('armed','firing')
         UNION ALL SELECT 'queuedPrompt',promptId,state FROM session_chat_queued_prompts
         WHERE projectId=?1 AND sessionId=?2 AND state!='queued'"
    ).map_err(sql_error)?;
    let held = deliveries
        .query_map(params![source_key.0, source_key.1], |r| {
            Ok(ReceiptEntry {
                kind: r.get(0)?,
                id: r.get(1)?,
                state: Some(r.get(2)?),
                title: "Settle the original delivery before handoff".into(),
                reason: "pendingOriginalDelivery".into(),
                owner: source_ref.to_owned(),
                recoverable: true,
                target_ref: None,
            })
        })
        .map_err(sql_error)?;
    for entry in held {
        receipt.blocked.push(entry.map_err(sql_error)?);
    }

    // 3. Queued chat prompts (`session_chat_queued_prompts` where `state = 'queued'`).
    {
        let mut stmt = db
            .prepare(
                "SELECT promptId, text, createdAt FROM session_chat_queued_prompts \
                 WHERE projectId = ?1 AND sessionId = ?2 AND state = 'queued' \
                 ORDER BY position ASC",
            )
            .map_err(sql_error)?;
        let queued: Vec<(String, String, String)> = stmt
            .query_map(params![source_key.0, source_key.1], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .map_err(sql_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(sql_error)?;
        let mut next_pos: i64 = db
            .query_row(
                "SELECT COALESCE(MAX(position), -1) + 1 FROM session_chat_queued_prompts \
                 WHERE projectId = ?1 AND sessionId = ?2",
                params![dest_key.0, dest_key.1],
                |row| row.get(0),
            )
            .map_err(sql_error)?;
        for (prompt_id, text, _created_at) in queued {
            let preview: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
            let short_title: String = preview.chars().take(90).collect();
            let fp = handoff_item_fingerprint(&["queued_prompt", &prompt_id]);
            if let Some(existing) =
                find_imported_item(db, source_key, dest_key, "queued_prompt", &fp)
            {
                receipt.already_owned.push(ReceiptEntry {
                    kind: "queuedPrompt".to_string(),
                    id: prompt_id,
                    title: short_title,
                    state: Some("queued".to_string()),
                    reason: "alreadyTransferred".to_string(),
                    owner: dest_ref.to_string(),
                    recoverable: false,
                    target_ref: Some(existing),
                });
                continue;
            }
            if !options.dry_run {
                crate::session_chat_queue::bump_queue_version(db, &source_key.0, &source_key.1)?;
                let version =
                    crate::session_chat_queue::bump_queue_version(db, &dest_key.0, &dest_key.1)?;
                db.execute(
                    "UPDATE session_chat_queued_prompts \
                     SET projectId = ?1, sessionId = ?2, position = ?3, updatedAt = ?4, version = ?6 \
                     WHERE promptId = ?5",
                    params![dest_key.0, dest_key.1, next_pos, now, prompt_id,version],
                )
                .map_err(sql_error)?;
                if crate::session_chat_queue_suggestions::is_entry(db, &prompt_id) {
                    crate::session_needs_you::follow_queued_entry(
                        db,
                        (&source_key.0, &source_key.1),
                        (&dest_key.0, &dest_key.1),
                        &prompt_id,
                    )?;
                    queued_suggestions_moved = true;
                }
                next_pos += 1;
                record_imported_item(
                    db,
                    source_key,
                    dest_key,
                    "queued_prompt",
                    &fp,
                    &prompt_id,
                    hid,
                )?;
            }
            queued_prompts_moved += 1;
            receipt.moved.push(ReceiptEntry {
                kind: "queuedPrompt".to_string(),
                id: prompt_id.clone(),
                title: short_title,
                state: Some("queued".to_string()),
                reason: "movedQueuedMessage".to_string(),
                owner: dest_ref.to_string(),
                recoverable: true,
                target_ref: Some(prompt_id),
            });
        }
    }

    // 4. Passive coordinator digests & unlinked Live page reminders + held `--with-next` notes.
    //    In-memory secret-request repointing runs post-commit via `ImportPostCommit`.
    let repoint_secret_requests = !options.dry_run;
    let (digest_lines_moved, unlinked_pages_moved) =
        transfer_coordinator_digests(db, source_key, dest_key, options.dry_run);
    if digest_lines_moved > 0 {
        receipt.moved.push(ReceiptEntry {
            kind: "digest".to_string(),
            id: format!("digest:{}", source_key.1),
            title: format!("{digest_lines_moved} pending passive digest line(s)"),
            state: Some("pending".to_string()),
            reason: "movedPendingDigest".to_string(),
            owner: dest_ref.to_string(),
            recoverable: true,
            target_ref: Some(dest_ref.to_string()),
        });
    }
    if unlinked_pages_moved > 0 {
        receipt.moved.push(ReceiptEntry {
            kind: "digest".to_string(),
            id: format!("unlinked-pages:{}", source_key.1),
            title: format!("{unlinked_pages_moved} unlinked Live page reminder(s)"),
            state: Some("pending".to_string()),
            reason: "movedUnlinkedPageReminders".to_string(),
            owner: dest_ref.to_string(),
            recoverable: true,
            target_ref: Some(dest_ref.to_string()),
        });
    }

    let held = crate::session_chat_send::merge_held_for_handoff(
        db,
        (&source_key.0, &source_key.1),
        (&dest_key.0, &dest_key.1),
        options.dry_run,
    )?;
    if held.is_none() {
        receipt.blocked.push(ReceiptEntry {
            kind: "heldNote".into(),
            id: source_ref.to_owned(),
            title: "Settle held messages in either chat first".into(),
            state: Some("held".into()),
            reason: "pendingOriginalDelivery".into(),
            owner: source_ref.to_owned(),
            recoverable: true,
            target_ref: None,
        });
    }
    for key in held.into_iter().flatten() {
        if !options.dry_run {
            record_imported_item(db, source_key, dest_key, "heldNote", &key, dest_ref, hid)?;
        }
        held_with_next_moved += 1;
        receipt.moved.push(ReceiptEntry {
            kind: "heldNote".to_string(),
            id: format!("held:{key}"),
            title: "Held message".to_string(),
            state: Some("held".to_string()),
            reason: "movedHeldWithNext".to_string(),
            owner: dest_ref.to_string(),
            recoverable: true,
            target_ref: Some(dest_ref.to_string()),
        });
    }

    // 5. Explicit owner-approved notes carried by explicit index selection or read-only reference.
    //    Never copies standing instructions or playbook overrides; only explicitly requested
    //    `carry_notes` indices or a compact reference pointer (`carry_notes_ref`).
    if !options.carry_notes.is_empty() || options.carry_notes_ref {
        if let Some(mut dest_coord) = read_coordinator(db, &dest_key.0, &dest_key.1)? {
            let mut dest_dirty = false;
            let mut selected_set: HashSet<usize> = HashSet::new();
            for &idx in &options.carry_notes {
                if idx == 0 || !selected_set.insert(idx) {
                    continue;
                }
                let Some(note) = source_coord.memory.get(idx - 1) else {
                    receipt.skipped.push(ReceiptEntry {
                        kind: "selectedNote".to_string(),
                        id: format!("memory:{idx}"),
                        title: format!("Memory note #{idx}"),
                        state: None,
                        reason: "noteIndexOutOfRange".to_string(),
                        owner: source_ref.to_string(),
                        recoverable: false,
                        target_ref: None,
                    });
                    continue;
                };
                let fp = handoff_item_fingerprint(&["selected_note", &idx.to_string(), &note.text]);
                if let Some(existing) =
                    find_imported_item(db, source_key, dest_key, "selected_note", &fp)
                {
                    receipt.already_owned.push(ReceiptEntry {
                        kind: "selectedNote".to_string(),
                        id: format!("memory:{idx}"),
                        title: note.text.chars().take(90).collect(),
                        state: Some("carried".to_string()),
                        reason: "alreadyTransferred".to_string(),
                        owner: dest_ref.to_string(),
                        recoverable: false,
                        target_ref: Some(existing),
                    });
                    continue;
                }
                let carried_text = format!(
                    "[Owner-approved note carried from {source_ref} #{idx}] {}",
                    note.text.trim()
                );
                if dest_coord.memory.iter().any(|m| {
                    m.text.eq_ignore_ascii_case(&carried_text)
                        || m.text.eq_ignore_ascii_case(note.text.trim())
                }) {
                    receipt.already_owned.push(ReceiptEntry {
                        kind: "selectedNote".to_string(),
                        id: format!("memory:{idx}"),
                        title: note.text.chars().take(90).collect(),
                        state: Some("carried".to_string()),
                        reason: "alreadyPresentInDestMemory".to_string(),
                        owner: dest_ref.to_string(),
                        recoverable: false,
                        target_ref: Some(dest_ref.to_string()),
                    });
                    continue;
                }
                let next_idx = dest_coord.memory.len() + 1;
                if !options.dry_run {
                    let new_id =
                        super::records::allocate_memory_note_id(db, dest_key, &dest_coord.memory);
                    dest_coord
                        .memory
                        .push(super::records::CoordinatorMemoryNote {
                            id: new_id,
                            text: carried_text,
                            created_at: now.clone(),
                            until: note.until.clone(),
                            for_release: note.for_release.clone(),
                        });
                    dest_dirty = true;
                    record_imported_item(
                        db,
                        source_key,
                        dest_key,
                        "selected_note",
                        &fp,
                        &format!("memory:{next_idx}"),
                        hid,
                    )?;
                }
                selected_notes_moved += 1;
                receipt.moved.push(ReceiptEntry {
                    kind: "selectedNote".to_string(),
                    id: format!("memory:{idx}"),
                    title: note.text.chars().take(90).collect(),
                    state: Some("carried".to_string()),
                    reason: "explicitlySelectedOwnerNote".to_string(),
                    owner: dest_ref.to_string(),
                    recoverable: true,
                    target_ref: Some(format!("memory:{next_idx}")),
                });
            }

            if options.carry_notes_ref && !source_coord.memory.is_empty() {
                let fp = handoff_item_fingerprint(&["notes_ref", source_ref]);
                if let Some(existing) =
                    find_imported_item(db, source_key, dest_key, "notes_ref", &fp)
                {
                    receipt.already_owned.push(ReceiptEntry {
                        kind: "selectedNote".to_string(),
                        id: format!("notes-ref:{}", source_key.1),
                        title: format!(
                            "Reference to {} predecessor note(s) on {source_ref}",
                            source_coord.memory.len()
                        ),
                        state: Some("referenced".to_string()),
                        reason: "alreadyTransferred".to_string(),
                        owner: dest_ref.to_string(),
                        recoverable: false,
                        target_ref: Some(existing),
                    });
                } else {
                    let ref_text = format!(
                        "Predecessor approved notes reference: {} note(s) remain archived on {} (inspect via `ghostex coordinator status --session {} --json`, never copy v1 playbook rules).",
                        source_coord.memory.len(),
                        source_ref,
                        source_ref
                    );
                    let next_idx = dest_coord.memory.len() + 1;
                    if !options.dry_run {
                        let new_id = super::records::allocate_memory_note_id(
                            db,
                            dest_key,
                            &dest_coord.memory,
                        );
                        dest_coord
                            .memory
                            .push(super::records::CoordinatorMemoryNote {
                                id: new_id,
                                text: ref_text,
                                created_at: now.clone(),
                                until: None,
                                for_release: None,
                            });
                        dest_dirty = true;
                        record_imported_item(
                            db,
                            source_key,
                            dest_key,
                            "notes_ref",
                            &fp,
                            &format!("memory:{next_idx}"),
                            hid,
                        )?;
                    }
                    selected_notes_moved += 1;
                    receipt.moved.push(ReceiptEntry {
                        kind: "selectedNote".to_string(),
                        id: format!("notes-ref:{}", source_key.1),
                        title: format!(
                            "Reference to {} predecessor note(s) on {source_ref}",
                            source_coord.memory.len()
                        ),
                        state: Some("referenced".to_string()),
                        reason: "carriedByReference".to_string(),
                        owner: dest_ref.to_string(),
                        recoverable: true,
                        target_ref: Some(format!("memory:{next_idx}")),
                    });
                }
            }
            if dest_dirty && !options.dry_run {
                write_coordinator(db, &dest_coord)?;
            }
        }
    }

    Ok(ExtraTransferOutcome {
        delayed_sends_moved,
        queued_prompts_moved,
        queued_suggestions_moved,
        digest_lines_moved,
        unlinked_pages_moved,
        held_with_next_moved,
        selected_notes_moved,
        repoint_secret_requests,
        receipt_entries: receipt,
    })
}

/// Discovers sessions that carry `startedByCoordinator` pointing at `source_key` but have no
/// `coordinator_threads` row (orphaned links that older imports completely missed).
pub(crate) fn find_orphaned_started_threads(
    repository: &DomainRepository<'_>,
    source_key: &SessionKey,
    already_linked: &HashSet<SessionKey>,
) -> Result<Vec<(SessionKey, Value)>, DomainStateError> {
    let sessions = repository.list_sessions(None)?;
    let mut found = Vec::new();
    for session in sessions {
        let Some(marker) = session
            .pointer(&format!("/runtimeSettings/{STARTED_BY_COORDINATOR_KEY}"))
            .and_then(Value::as_object)
        else {
            continue;
        };
        let cpid = marker
            .get("coordinatorProjectId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let csid = marker
            .get("coordinatorSessionId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if cpid != source_key.0 || csid != source_key.1 {
            continue;
        }
        let pid = session
            .get("projectId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let sid = session
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        if pid.is_empty() || sid.is_empty() {
            continue;
        }
        let key = (pid, sid);
        // The launch marker is historical. An explicit link (including
        // one already moved on the previous attempt) always wins.
        if already_linked.contains(&key)
            || super::records::read_thread(repository.db, &key.0, &key.1)?.is_some()
            || read_coordinator(repository.db, &key.0, &key.1)?.is_some()
            || crate::gbots::chat_of(&session).is_some()
            || crate::chief::read_record(repository.db).is_some_and(|c| c.key() == key)
        {
            continue;
        }
        found.push((key, session));
    }
    Ok(found)
}

fn row_to_handoff(row: &rusqlite::Row<'_>) -> rusqlite::Result<RoleHandoffRecord> {
    let options_str: String = row.get(12)?;
    let receipt_str: String = row.get(13)?;
    let unresolved: i64 = row.get(14)?;
    Ok(RoleHandoffRecord {
        handoff_id: row.get(0)?,
        role_id: row.get(1)?,
        role_kind: row.get(2)?,
        source_server_id: row.get(3)?,
        source_project_id: row.get(4)?,
        source_session_id: row.get(5)?,
        source_global_ref: row.get(6)?,
        target_server_id: row.get(7)?,
        target_project_id: row.get(8)?,
        target_session_id: row.get(9)?,
        target_global_ref: row.get(10)?,
        state: row.get(11)?,
        options_json: serde_json::from_str(&options_str).unwrap_or_else(|_| json!({})),
        receipt_json: serde_json::from_str(&receipt_str).unwrap_or_else(|_| json!({})),
        unresolved_count: unresolved.max(0) as usize,
        acknowledged_at: row.get(15)?,
        acknowledged_by: row.get(16)?,
        committed_at: row.get(17)?,
        created_by: row.get(18)?,
        created_at: row.get(19)?,
        updated_at: row.get(20)?,
    })
}

pub fn read_handoff(
    db: &Connection,
    handoff_id: &str,
) -> Result<Option<RoleHandoffRecord>, DomainStateError> {
    db.query_row(
        "SELECT handoffId, roleId, roleKind, sourceServerId, sourceProjectId, sourceSessionId, sourceGlobalRef, \
                targetServerId, targetProjectId, targetSessionId, targetGlobalRef, state, optionsJson, \
                receiptJson, unresolvedCount, acknowledgedAt, acknowledgedBy, committedAt, createdBy, createdAt, updatedAt \
         FROM role_handoffs WHERE handoffId = ?1",
        params![handoff_id],
        row_to_handoff,
    )
    .optional()
    .map_err(sql_error)
}

pub fn list_handoffs(
    db: &Connection,
    session_filter: Option<&SessionKey>,
    limit: usize,
) -> Result<Vec<RoleHandoffRecord>, DomainStateError> {
    let mut out = Vec::new();
    if let Some(key) = session_filter {
        let mut stmt = db
            .prepare(
                "SELECT handoffId, roleId, roleKind, sourceServerId, sourceProjectId, sourceSessionId, sourceGlobalRef, \
                        targetServerId, targetProjectId, targetSessionId, targetGlobalRef, state, optionsJson, \
                        receiptJson, unresolvedCount, acknowledgedAt, acknowledgedBy, committedAt, createdBy, createdAt, updatedAt \
                 FROM role_handoffs \
                 WHERE (sourceProjectId = ?1 AND sourceSessionId = ?2) OR (targetProjectId = ?1 AND targetSessionId = ?2) \
                 ORDER BY updatedAt DESC LIMIT ?3",
            )
            .map_err(sql_error)?;
        let rows = stmt
            .query_map(params![key.0, key.1, limit as i64], row_to_handoff)
            .map_err(sql_error)?;
        for row in rows {
            out.push(row.map_err(sql_error)?);
        }
    } else {
        let mut stmt = db
            .prepare(
                "SELECT handoffId, roleId, roleKind, sourceServerId, sourceProjectId, sourceSessionId, sourceGlobalRef, \
                        targetServerId, targetProjectId, targetSessionId, targetGlobalRef, state, optionsJson, \
                        receiptJson, unresolvedCount, acknowledgedAt, acknowledgedBy, committedAt, createdBy, createdAt, updatedAt \
                 FROM role_handoffs ORDER BY updatedAt DESC LIMIT ?1",
            )
            .map_err(sql_error)?;
        let rows = stmt
            .query_map(params![limit as i64], row_to_handoff)
            .map_err(sql_error)?;
        for row in rows {
            out.push(row.map_err(sql_error)?);
        }
    }
    Ok(out)
}

pub(crate) fn write_handoff(
    db: &Connection,
    record: &RoleHandoffRecord,
) -> Result<(), DomainStateError> {
    let options_str = serde_json::to_string(&record.options_json).unwrap_or_else(|_| "{}".into());
    let receipt_str = serde_json::to_string(&record.receipt_json).unwrap_or_else(|_| "{}".into());
    db.execute(
        "INSERT INTO role_handoffs ( \
            handoffId, roleId, roleKind, sourceServerId, sourceProjectId, sourceSessionId, sourceGlobalRef, \
            targetServerId, targetProjectId, targetSessionId, targetGlobalRef, state, optionsJson, \
            receiptJson, unresolvedCount, acknowledgedAt, acknowledgedBy, committedAt, createdBy, createdAt, updatedAt \
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21) \
         ON CONFLICT(handoffId) DO UPDATE SET \
            roleId = excluded.roleId, \
            targetServerId = excluded.targetServerId, \
            targetProjectId = excluded.targetProjectId, \
            targetSessionId = excluded.targetSessionId, \
            targetGlobalRef = excluded.targetGlobalRef, \
            state = excluded.state, \
            optionsJson = excluded.optionsJson, \
            receiptJson = excluded.receiptJson, \
            unresolvedCount = excluded.unresolvedCount, \
            acknowledgedAt = excluded.acknowledgedAt, \
            acknowledgedBy = excluded.acknowledgedBy, \
            committedAt = excluded.committedAt, \
            updatedAt = excluded.updatedAt",
        params![
            record.handoff_id,
            record.role_id,
            record.role_kind,
            record.source_server_id,
            record.source_project_id,
            record.source_session_id,
            record.source_global_ref,
            record.target_server_id,
            record.target_project_id,
            record.target_session_id,
            record.target_global_ref,
            record.state,
            options_str,
            receipt_str,
            record.unresolved_count as i64,
            record.acknowledged_at,
            record.acknowledged_by,
            record.committed_at,
            record.created_by,
            record.created_at,
            record.updated_at,
        ],
    )
    .map_err(sql_error)?;
    Ok(())
}

/// True when `key` is currently part of an active (uncommitted) handoff so cleanup sweeps hold it.
pub fn session_in_active_handoff(db: &Connection, key: &SessionKey) -> Option<String> {
    active_handoff(db, key)
        // A move to another computer holds it the same way.
        .or_else(|| crate::coordinator_move::on_its_way(db, key))
}

/// Whether `key` is one of the two of a handoff that isn't over.
pub(crate) fn on_a_handoff(db: &Connection, key: &SessionKey) -> bool {
    active_handoff(db, key).is_some()
}

fn active_handoff(db: &Connection, key: &SessionKey) -> Option<String> {
    try_active_handoff(db, key).ok().flatten()
}

pub(super) fn try_active_handoff(
    db: &Connection,
    key: &SessionKey,
) -> Result<Option<String>, DomainStateError> {
    db.query_row(
        "SELECT handoffId FROM role_handoffs \
         WHERE state IN ('preparing', 'transferred', 'acknowledged') \
           AND ((sourceProjectId = ?1 AND sourceSessionId = ?2) \
             OR (targetProjectId = ?1 AND targetSessionId = ?2)) \
         LIMIT 1",
        params![key.0, key.1],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .map_err(sql_error)
}

#[path = "handoff/operation.rs"]
mod operation;
pub(crate) use operation::handle_role_handoff_http;
