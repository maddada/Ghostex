//! One-click user confirmation for agent-initiated main-coordinator merge-imports (row 19, #1604).
//!
//! CDXC:Coordinators 2026-12-29 DECISION (Choice B):
//! When the user initiates a same-project v2 -> main coordinator import from their own device (or
//! via a verified owner-relayed management header from a paired computer), it runs immediately.
//! When any agent session or non-owner peer starts it, Ghostex posts one short confirmation card
//! naming both coordinators and what would move, with one click ("Take over") to agree, and moves
//! nothing beforehand. Only an owner device may approve or cancel the card (`owner_caller == true`),
//! and the source coordinator's records stay kept intact so nothing is lost.

use std::sync::Arc;

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::import::{
    deliver_old_coordinator_note, run_coordinator_import, ImportOptions,
    IMPORT_COORDINATOR_WORK_ENDPOINT,
};
use super::playbook::{in_write_transaction, read_metadata, write_metadata};
use super::records::{now_iso, SessionKey};
use super::standing_rules::sanitize_attribution_title;
use super::v2_rollout::is_coordinator_v2;
use crate::domain::{DomainRepository, DomainStateError};
use crate::server::AppState;
use crate::session_needs_you::NeedsYouRecord;

const PENDING_MAIN_IMPORT_PREFIX: &str = "coordinatorPendingMainImport/v1";

/// Internal param stamped exclusively by `route_http/dispatch.rs` when a paired peer computer
/// (`owner_issued`) relays `/api/importCoordinatorWork` with `RELAYED_MANAGEMENT_HEADER: 1`.
/// Stripped from every incoming request body before checking headers so callers can never spoof it.
pub(crate) const RELAYED_IMPORT_OWNER_PARAM: &str = "_relayedImportOwner";

/// Verifies relayed owner authority for `/api/importCoordinatorWork` strictly from the verified
/// peer identity and HTTP header, never from the JSON body.
pub(crate) fn mark_relayed_import_authority(
    caller: &crate::security::Principal,
    endpoint_path: &str,
    headers: &axum::http::HeaderMap,
    body: &mut Value,
) {
    if let Some(params) = body.get_mut("params").and_then(Value::as_object_mut) {
        params.remove(RELAYED_IMPORT_OWNER_PARAM);
    }
    if endpoint_path != IMPORT_COORDINATOR_WORK_ENDPOINT {
        return;
    }
    let crate::security::Principal::Peer { server_id, .. } = caller else {
        return;
    };
    if !crate::connected_computers::owner_issued(server_id) {
        return;
    }
    if headers
        .get(super::RELAYED_MANAGEMENT_HEADER)
        .is_some_and(|v| v.as_bytes() == b"1")
    {
        if let Some(params) = body.get_mut("params").and_then(Value::as_object_mut) {
            params.insert(RELAYED_IMPORT_OWNER_PARAM.to_string(), json!(true));
        }
    }
}

fn storage_key(dest: &SessionKey) -> String {
    format!("{PENDING_MAIN_IMPORT_PREFIX}/{}/{}", dest.0, dest.1)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingMainImport {
    pub tag: String,
    pub source_project_id: String,
    pub source_session_id: String,
    pub include_sleeping: bool,
    pub skip_sleeping: bool,
    pub include_parked: bool,
    pub no_page: bool,
    pub no_note: bool,
    pub created_at: String,
    #[serde(default)]
    pub dismissed: bool,
}

fn read_pending(db: &Connection, dest: &SessionKey) -> Vec<PendingMainImport> {
    let raw = read_metadata(db, &storage_key(dest)).unwrap_or_else(|_| json!({}));
    raw.get("pending")
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}

fn write_pending(
    db: &Connection,
    dest: &SessionKey,
    list: &[PendingMainImport],
) -> Result<(), DomainStateError> {
    if list.is_empty() {
        let _ = db.execute("DELETE FROM metadata WHERE key = ?1", [storage_key(dest)]);
        return Ok(());
    }
    write_metadata(db, &storage_key(dest), &json!({ "pending": list }))
}

/// Returns `true` when `tag` belongs to an active (non-dismissed) pending main-coordinator
/// takeover confirmation card.
pub fn is_pending_tag(db: &Connection, dest: &SessionKey, tag: &str) -> bool {
    let upper = tag.trim().to_ascii_uppercase();
    if upper.is_empty() {
        return false;
    }
    read_pending(db, dest)
        .iter()
        .any(|p| !p.dismissed && p.tag.eq_ignore_ascii_case(&upper))
}

/// Returns `true` when `tag` belongs to any (active or dismissed) pending main-coordinator
/// takeover confirmation card, so `op: "restore"` can refuse non-owner callers.
pub fn has_any_pending_tag(db: &Connection, dest: &SessionKey, tag: &str) -> bool {
    let upper = tag.trim().to_ascii_uppercase();
    if upper.is_empty() {
        return false;
    }
    read_pending(db, dest)
        .iter()
        .any(|p| p.tag.eq_ignore_ascii_case(&upper))
}

/// The tags of every takeover card of `dest`, dismissed ones too. Their buttons work only on this
/// computer, so none goes along to another one (joined_chat/open_asks.rs).
pub(crate) fn pending_tags(
    db: &Connection,
    dest: &SessionKey,
) -> Result<Vec<String>, DomainStateError> {
    // A failed read is an error here, not "no card".
    read_metadata(db, &storage_key(dest))?;
    Ok(read_pending(db, dest).into_iter().map(|p| p.tag).collect())
}

/// `dest` is on another computer now, so what its cards asked is over.
pub(crate) fn forget_pending(db: &Connection, dest: &SessionKey) -> Result<(), DomainStateError> {
    db.execute("DELETE FROM metadata WHERE key = ?1", [storage_key(dest)])
        .map_err(super::records::sql_error)?;
    Ok(())
}

/// Restores a dismissed pending takeover record when the user clicks Undo on the Inbox toast.
pub fn restore_dismissed(db: &Connection, dest: &SessionKey, tag: &str) {
    let upper = tag.trim().to_ascii_uppercase();
    if upper.is_empty() {
        return;
    }
    let _ = in_write_transaction(db, |tx| {
        let mut list = read_pending(tx, dest);
        let mut changed = false;
        for entry in &mut list {
            if entry.tag.eq_ignore_ascii_case(&upper) && entry.dismissed {
                entry.dismissed = false;
                changed = true;
            }
        }
        if changed {
            write_pending(tx, dest, &list)?;
        }
        Ok(())
    });
}

/// Drops a pending takeover entry when its card is left behind during an import/handoff of
/// `source_key` (so a dead confirmation card never moves to another chat).
pub fn drop_pending_tag(db: &Connection, dest: &SessionKey, tag: &str) {
    let upper = tag.trim().to_ascii_uppercase();
    if upper.is_empty() {
        return;
    }
    let _ = in_write_transaction(db, |tx| {
        let mut list = read_pending(tx, dest);
        let before = list.len();
        list.retain(|p| !p.tag.eq_ignore_ascii_case(&upper));
        if list.len() != before {
            write_pending(tx, dest, &list)?;
        }
        Ok(())
    });
}

fn preview_summary_parts(preview: &Value) -> Vec<String> {
    let mut parts = Vec::new();
    let counts = &preview["counts"];
    let push_count = |parts: &mut Vec<String>, n: u64, singular: &str, plural: &str| {
        if n > 0 {
            parts.push(format!("{n} {}", if n == 1 { singular } else { plural }));
        }
    };
    push_count(
        &mut parts,
        counts["workItems"].as_u64().unwrap_or(0),
        "open work item",
        "open work items",
    );
    push_count(
        &mut parts,
        counts["threads"].as_u64().unwrap_or(0),
        "worker thread",
        "worker threads",
    );
    push_count(
        &mut parts,
        counts["todos"].as_u64().unwrap_or(0) + counts["forms"].as_u64().unwrap_or(0),
        "open ask",
        "open asks",
    );
    push_count(
        &mut parts,
        counts["pages"].as_u64().unwrap_or(0) + counts["comingPages"].as_u64().unwrap_or(0),
        "Live page",
        "Live pages",
    );
    if let Some(m) = preview.get("mergedFromV2").filter(|v| v.is_object()) {
        if m["goalAdded"] == true {
            parts.push("goal".to_string());
        }
        if m["instructionsAdded"] == true {
            parts.push("standing instructions".to_string());
        }
        push_count(
            &mut parts,
            m["memoryNotesAdded"].as_u64().unwrap_or(0),
            "memory note",
            "memory notes",
        );
        let rules = m["standingRulesAdded"].as_u64().unwrap_or(0);
        if rules > 0 {
            parts.push(format!(
                "{rules} standing {} (unconfirmed stay unconfirmed)",
                if rules == 1 { "rule" } else { "rules" }
            ));
        }
    }
    parts
}

/// Posts (or reuses) a single 1-click user confirmation card on `dest_key` naming both
/// coordinators and what would move. Moves nothing until the user clicks "Take over".
pub(crate) fn request_confirmation(
    state: &Arc<AppState>,
    db: &Connection,
    repository: &DomainRepository<'_>,
    source_key: &SessionKey,
    dest_key: &SessionKey,
    options: &ImportOptions,
    preview: Value,
) -> Result<Value, DomainStateError> {
    let raw_source_title = preview
        .pointer("/from/title")
        .and_then(Value::as_str)
        .unwrap_or(&source_key.1);
    let source_title = {
        let clean = sanitize_attribution_title(raw_source_title);
        if clean.is_empty() {
            source_key.1.clone()
        } else {
            clean
        }
    };
    let source_ref = preview
        .pointer("/from/globalRef")
        .and_then(Value::as_str)
        .unwrap_or(&source_key.1)
        .to_string();
    let raw_dest_title = preview
        .pointer("/to/title")
        .and_then(Value::as_str)
        .unwrap_or(&dest_key.1);
    let dest_title = {
        let clean = sanitize_attribution_title(raw_dest_title);
        if clean.is_empty() {
            dest_key.1.clone()
        } else {
            clean
        }
    };
    let dest_ref = preview
        .pointer("/to/globalRef")
        .and_then(Value::as_str)
        .unwrap_or(&dest_key.1)
        .to_string();

    // Check atomically whether an open card for `(source_key, dest_key)` already exists.
    let existing_tag = in_write_transaction(db, |tx| {
        let mut list = read_pending(tx, dest_key);
        let session = repository.get_session(&dest_key.0, &dest_key.1)?;
        let open_tags: std::collections::HashSet<String> = session
            .as_ref()
            .map(|s| {
                NeedsYouRecord::of(s)
                    .open
                    .into_iter()
                    .map(|it| it.tag.to_ascii_uppercase())
                    .collect()
            })
            .unwrap_or_default();
        let settled_tags: std::collections::HashSet<String> = session
            .as_ref()
            .map(|s| {
                NeedsYouRecord::of(s)
                    .settled
                    .into_iter()
                    .map(|it| it.tag.to_ascii_uppercase())
                    .collect()
            })
            .unwrap_or_default();
        let before = list.len();
        // Keep active open entries and recently-dismissed entries (for Inbox Undo); prune gone ones.
        list.retain(|p| {
            let up = p.tag.to_ascii_uppercase();
            if p.dismissed {
                settled_tags.contains(&up)
            } else {
                open_tags.contains(&up)
            }
        });
        if list.len() != before {
            write_pending(tx, dest_key, &list)?;
        }
        Ok(list
            .iter()
            .find(|p| {
                !p.dismissed
                    && p.source_project_id == source_key.0
                    && p.source_session_id == source_key.1
            })
            .map(|p| p.tag.clone()))
    })?;

    if let Some(tag) = existing_tag {
        return Ok(json!({
            "status": "awaitingConfirmation",
            "pendingApproval": true,
            "alreadyOpen": true,
            "confirmTag": tag,
            "from": preview["from"],
            "to": preview["to"],
            "preview": preview,
            "message": format!(
                "Confirmation card ({tag}) is already waiting for you before taking over \"{source_title}\" into \"{dest_title}\". Nothing has moved yet."
            ),
        }));
    }

    let parts = preview_summary_parts(&preview);
    let what_moves = if parts.is_empty() {
        "any remaining open work".to_string()
    } else {
        parts.join(", ")
    };
    let card_title = format!("Take over \"{source_title}\" into \"{dest_title}\"?");
    let card_detail = format!(
        "From: \"{source_title}\" ({source_ref})\nInto: \"{dest_title}\" ({dest_ref})\n\nMoves: {what_moves}.\n\n\"{dest_title}\" keeps its own goal and Control panel settings, and \"{source_title}\"'s records stay kept so nothing is lost. Click Take over to run this now, or Cancel."
    );
    let tag = crate::session_needs_you::add_ghostex_question_item(
        state,
        db,
        repository,
        &dest_key.0,
        &dest_key.1,
        &card_title,
        &card_detail,
        &["Take over", "Cancel"],
        "Take over",
    )?;
    let new_entry = PendingMainImport {
        tag: tag.clone(),
        source_project_id: source_key.0.clone(),
        source_session_id: source_key.1.clone(),
        include_sleeping: options.include_sleeping,
        skip_sleeping: options.skip_sleeping,
        include_parked: options.include_parked,
        no_page: options.no_page,
        no_note: options.no_note,
        created_at: now_iso(),
        dismissed: false,
    };
    in_write_transaction(db, |tx| {
        let mut list = read_pending(tx, dest_key);
        list.push(new_entry.clone());
        write_pending(tx, dest_key, &list)
    })?;

    Ok(json!({
        "status": "awaitingConfirmation",
        "pendingApproval": true,
        "alreadyOpen": false,
        "confirmTag": tag,
        "from": preview["from"],
        "to": preview["to"],
        "preview": preview,
        "message": format!(
            "Confirmation card ({tag}) posted in chat and Inbox before taking over \"{source_title}\" into \"{dest_title}\". Nothing has moved yet."
        ),
    }))
}

/// Handles a 1-click Take over / Cancel / Dismiss answer on a pending takeover confirmation card.
/// - Strictly requires `owner_caller == true`.
/// - On Dismiss (`outcome == "dismissed"`), marks `dismissed = true` instead of deleting so Inbox
///   Undo can restore the card and its pending takeover cleanly.
/// - On Take over, keeps the pending entry until `run_coordinator_import` succeeds; if the import
///   fails, restores the settled card back onto `dest_key` so the user can retry or cancel.
pub(crate) fn handle_confirm_answer(
    state: &Arc<AppState>,
    db: &Connection,
    repository: &DomainRepository<'_>,
    dest_key: &SessionKey,
    tag: &str,
    outcome: &str,
    answer: &str,
    owner_caller: bool,
) -> Result<Option<Value>, DomainStateError> {
    let upper = tag.trim().to_ascii_uppercase();
    if upper.is_empty() {
        return Ok(None);
    }
    let pending_opt = read_pending(db, dest_key)
        .into_iter()
        .find(|p| !p.dismissed && p.tag.eq_ignore_ascii_case(&upper));
    let Some(pending) = pending_opt else {
        return Ok(None);
    };
    if !owner_caller {
        return Err(DomainStateError {
            code: "forbidden",
            message: "Only the user can approve taking over another coordinator.".to_string(),
        });
    }

    let approved = outcome == "answered" && answer.trim().eq_ignore_ascii_case("Take over");
    if outcome == "dismissed" || !approved {
        in_write_transaction(db, |tx| {
            let mut list = read_pending(tx, dest_key);
            for entry in &mut list {
                if entry.tag.eq_ignore_ascii_case(&upper) {
                    entry.dismissed = true;
                }
            }
            write_pending(tx, dest_key, &list)
        })?;
        return Ok(Some(json!({
            "item": upper,
            "answered": answer,
            "settled": true,
            "coordinatorImportExecuted": false,
        })));
    }

    let source_key = (pending.source_project_id, pending.source_session_id);
    let import_attempt = (|| -> Result<(Value, Option<super::OldCoordinatorNote>, Vec<super::MovedRemoteThread>), DomainStateError> {
        if source_key.0 != dest_key.0
            || !is_coordinator_v2(db, &source_key)
            || !is_coordinator_v2(db, dest_key)
        {
            return Err(DomainStateError::bad_request(
                "Takeover requires two Coordinator v2 chats in the same project.",
            ));
        }
        let opts = ImportOptions {
            dry_run: false,
            include_sleeping: pending.include_sleeping,
            skip_sleeping: pending.skip_sleeping,
            no_page: pending.no_page,
            no_note: pending.no_note,
            include_parked: pending.include_parked,
            transfer_pending: true,
            merge_into_main: true,
            ..ImportOptions::default()
        };
        run_coordinator_import(state, db, repository, &source_key, dest_key, &opts)
    })();

    let (result, old_note, moved_remote) = match import_attempt {
        Ok(ok) => ok,
        Err(err) => {
            // Keep the pending entry and restore the confirmation card so the user sees the
            // failure and can retry or cancel instead of losing the card silently.
            let _lock = crate::session_needs_you::write_lock();
            if let Ok(Some(session)) = repository.get_session(&dest_key.0, &dest_key.1) {
                let mut record = NeedsYouRecord::of(&session);
                if record.restore(&upper) {
                    if crate::session_needs_you::write_record(db, &dest_key.0, &dest_key.1, &record)
                        .is_ok()
                    {
                        crate::session_needs_you::notify_changed_without_delta(
                            state,
                            db,
                            &dest_key.0,
                            &dest_key.1,
                            &record,
                        );
                    }
                }
            }
            drop(_lock);
            return Err(err);
        }
    };

    // Only delete the pending entry once the import transaction has committed.
    drop_pending_tag(db, dest_key, &upper);

    if (!moved_remote.is_empty() || old_note.is_some())
        && tokio::runtime::Handle::try_current().is_ok()
    {
        let st = state.clone();
        tokio::spawn(async move {
            for moved in moved_remote {
                let _ = crate::server::sync_moved_remote_thread_peer(moved).await;
            }
            if let Some(note) = old_note {
                let _ = deliver_old_coordinator_note(&st, note).await;
            }
        });
    }

    super::record_forwarded_ask_echo(dest_key, "", &upper, answer);
    Ok(Some(json!({
        "item": upper,
        "answered": answer,
        "settled": true,
        "forwardedToThread": true,
        "coordinatorImportExecuted": true,
        "import": result,
    })))
}
