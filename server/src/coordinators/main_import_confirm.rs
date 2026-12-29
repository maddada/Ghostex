//! One-click user confirmation for agent-initiated main-coordinator merge-imports (row 19, #1604).
//!
//! CDXC:Coordinators 2026-12-29 DECISION (Choice B):
//! When the user initiates a same-project v2 -> main coordinator import from their own device, it
//! runs immediately. When any agent session starts it, Ghostex posts one short confirmation card
//! naming both coordinators and what would move, with one click ("Take over") to agree, and moves
//! nothing beforehand. Only an owner device may approve the card (`owner_caller == true`), and
//! the source coordinator's records stay kept intact so nothing is lost.

use std::sync::Arc;

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::import::{deliver_old_coordinator_note, run_coordinator_import, ImportOptions};
use super::playbook::{read_metadata, write_metadata};
use super::records::{now_iso, SessionKey};
use super::v2_rollout::is_coordinator_v2;
use crate::domain::{DomainRepository, DomainStateError};
use crate::server::AppState;
use crate::session_needs_you::NeedsYouRecord;

const PENDING_MAIN_IMPORT_PREFIX: &str = "coordinatorPendingMainImport/v1";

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

/// Returns `true` when `tag` belongs to a pending main-coordinator takeover confirmation card.
pub fn is_pending_tag(db: &Connection, dest: &SessionKey, tag: &str) -> bool {
    let upper = tag.trim().to_ascii_uppercase();
    if upper.is_empty() {
        return false;
    }
    read_pending(db, dest)
        .iter()
        .any(|p| p.tag.eq_ignore_ascii_case(&upper))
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
    let source_title = preview
        .pointer("/from/title")
        .and_then(Value::as_str)
        .unwrap_or(&source_key.1)
        .to_string();
    let source_ref = preview
        .pointer("/from/globalRef")
        .and_then(Value::as_str)
        .unwrap_or(&source_key.1)
        .to_string();
    let dest_title = preview
        .pointer("/to/title")
        .and_then(Value::as_str)
        .unwrap_or(&dest_key.1)
        .to_string();
    let dest_ref = preview
        .pointer("/to/globalRef")
        .and_then(Value::as_str)
        .unwrap_or(&dest_key.1)
        .to_string();

    let mut list = read_pending(db, dest_key);
    let open_tags: std::collections::HashSet<String> = repository
        .get_session(&dest_key.0, &dest_key.1)?
        .map(|s| {
            NeedsYouRecord::of(&s)
                .open
                .into_iter()
                .map(|it| it.tag.to_ascii_uppercase())
                .collect()
        })
        .unwrap_or_default();
    // Prune stale pending records whose card is no longer open.
    list.retain(|p| open_tags.contains(&p.tag.to_ascii_uppercase()));

    if let Some(existing) = list
        .iter()
        .find(|p| p.source_project_id == source_key.0 && p.source_session_id == source_key.1)
    {
        let tag = existing.tag.clone();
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
    list.push(PendingMainImport {
        tag: tag.clone(),
        source_project_id: source_key.0.clone(),
        source_session_id: source_key.1.clone(),
        include_sleeping: options.include_sleeping,
        skip_sleeping: options.skip_sleeping,
        include_parked: options.include_parked,
        no_page: options.no_page,
        no_note: options.no_note,
        created_at: now_iso(),
    });
    write_pending(db, dest_key, &list)?;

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
/// Strictly requires `owner_caller == true` to execute the takeover.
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
    let mut list = read_pending(db, dest_key);
    let Some(idx) = list.iter().position(|p| p.tag.eq_ignore_ascii_case(&upper)) else {
        return Ok(None);
    };
    if !owner_caller {
        return Err(DomainStateError {
            code: "forbidden",
            message: "Only the user can approve taking over another coordinator.".to_string(),
        });
    }
    let pending = list.remove(idx);
    write_pending(db, dest_key, &list)?;

    let approved = outcome == "answered" && answer.trim().eq_ignore_ascii_case("Take over");
    if !approved {
        return Ok(Some(json!({
            "item": upper,
            "answered": answer,
            "settled": true,
            "coordinatorImportExecuted": false,
        })));
    }

    let source_key = (pending.source_project_id, pending.source_session_id);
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
    let (result, old_note, moved_remote) =
        run_coordinator_import(state, db, repository, &source_key, dest_key, &opts)?;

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
