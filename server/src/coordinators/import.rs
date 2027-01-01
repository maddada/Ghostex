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
//! - Standalone open `sessionNeedsYou` to-dos and unseen non-suggestion status notes.
//! - Question forms still open in the chat, as Live pages that ask the same (`import/forms.rs`).
//! - Open Suggestion cards and reminder-type memory notes as **Later** work items (never memory).
//! - Pending / unread Live pages repointed in place (preserving `/visual/<id>`, drafts, scroll
//!   position, and `Q<n>` tags unless a tag collides on the destination, in which case asks, waits,
//!   to-dos, and page HTML remap together through one shared [`TransferTagState`]).
//! - What the user put off (Snooze, For later) on any of them, with its end.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};

use super::coming_pages::transfer_open_coming_pages;
use super::digest::record_coordinator_digest;
use super::handoff::{
    find_imported_item, find_orphaned_started_threads, handoff_item_fingerprint,
    record_imported_item, record_skipped_pending_deliveries, transfer_scheduled_reminders,
    transfer_supplementary_handoff_state, ReceiptEntry, TransferReceipt,
};
use super::panel::refresh_coordinator_panels;
use super::read_grants::clear_read_grants;
use super::records::{
    link_thread, list_threads_for, now_iso, read_coordinator, sql_error, write_coordinator,
    CoordinatorRecord, SessionKey, STARTED_BY_COORDINATOR_KEY,
};
use super::remote_threads::{list_remote_threads_for, MovedRemoteThread, RemoteThreadKey};
use super::state::{
    classify_thread_session, thread_needs_user_approval, ThreadProgress, ThreadState,
};
use super::thread_shelves::keep_thread_under_coordinator;
use super::v2_rollout::{is_coordinator_v2, ModelFallbackInfo};
use super::work::{
    after_work_items_committed, insert_new_work_item_in_tx, list_work_items, next_item_number,
    write_work_item_row, WorkEvent, WorkItem, WorkThread,
};
use super::work_requests::{
    list_archived_items, transfer_items_with_exclusions_and_numbers, TransferTagState,
};
use crate::domain::{DomainRepository, DomainStateError};
use crate::ids::create_global_session_ref;
use crate::presentation::{effective_lifecycle_state, project_session_title};
use crate::server::AppState;
use crate::session_chat_open_questions::PutOff;
use crate::session_needs_you::{NeedsYouItem, NeedsYouRecord, StatusNote};

pub const IMPORT_COORDINATOR_WORK_ENDPOINT: &str = "/api/importCoordinatorWork";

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
    /// When true (or when `include_sleeping` is true), resolved-but-still-open/sleeping threads
    /// parked for follow-up are carried across (preserving their resolved state) and every thread
    /// is explicitly accounted for in `receipt`.
    pub include_parked: bool,
    /// Explicit 1-based indices of owner-approved `source.memory` notes to carry over.
    pub carry_notes: Vec<usize>,
    /// Attach a compact read-only reference to predecessor notes without copying standing rules.
    pub carry_notes_ref: bool,
    /// Optional parent handoff ID used for deterministic deduplication and receipts.
    pub handoff_id: Option<String>,
    /// Only the verified source, an owner, or the local upgrade may move pending deliveries.
    pub transfer_pending: bool,
    /// When true and the source is already v2 (v2 -> v2 handoff), migrate goal, instructions,
    /// memory notes, standing rules (unconfirmed stay unconfirmed), Control panel settings, and
    /// item outcome targets/"done when" while keeping the source intact until commit.
    pub carry_v2_state: bool,
    /// Preserve original `W<n>` item numbers when free on the destination and raise the
    /// destination's number floor above the source's highest number (including archive).
    pub preserve_work_numbers: bool,
    /// Automations targeting the source session will repoint on handoff `commit` (so they are
    /// reported as moving on commit instead of left behind).
    pub automations_move_on_commit: bool,
    /// Model/effort fallback recorded when preparing a fresh successor session.
    pub model_fallback: Option<ModelFallbackInfo>,
    /// Notice recorded when the successor kept a stricter approval level instead of raising it.
    pub approval_not_raised: Option<String>,
    /// Internal: allow restoring back into a v1 source coordinator when cancelling an uncommitted
    /// handoff (`handoff cancel`). Normal imports always require a v2 destination.
    pub allow_v1_dest_on_cancel: bool,
    /// Internal: skip converting suggestion cards and reminder memory notes into Later work items
    /// (used when reversing a transfer on `handoff cancel` so copied notes are never duplicated).
    pub skip_later_conversions: bool,
    /// Internal: running as the reverse-restore pass of `handoff cancel` (skips work-item transfer
    /// so `restore_transferred_items_on_cancel` restores exact item numbers/parents/waits/asks,
    /// and ignores dropped-item withdrawn asks when preserving original `Q<n>` tags).
    pub cancel_restore: bool,
    /// When true (handoff into a pre-existing `--to` coordinator), fill only empty goal,
    /// instructions, and Control panel settings on the target so the existing target never loses
    /// its own words or switches.
    pub fill_only_empty_v2_state: bool,
    /// Internal: reverse item-number map (`dest_num -> orig_num`) supplied during `handoff cancel`
    /// so returning unseen status cards remap their `W<n>` item reference back to source's number.
    pub cancel_item_number_map: HashMap<i64, i64>,
    /// When true (set server-side only when the project's main v2 coordinator imports another v2
    /// coordinator of the same project), keep the main coordinator's own goal and Control panel
    /// settings while merging the other coordinator's goal, instructions, memory notes, standing
    /// rules (each attributed with where it came from, unconfirmed staying unconfirmed), and item
    /// targets/"done when" criteria in the same transaction.
    pub merge_into_main: bool,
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

const SUMMARY_PAGE_PENDING_PREFIX: &str = "pending:";

fn summary_page_marker(summary_fp: &str) -> String {
    format!("<!-- gx-import-summary-fp:{summary_fp} -->")
}

fn pending_summary_metadata_key(summary_fp: &str) -> String {
    format!("pendingImportSummary:{summary_fp}")
}

#[derive(serde::Serialize, serde::Deserialize)]
struct StoredPendingSummary {
    title: String,
    html: String,
}

fn write_pending_summary_payload(
    db: &Connection,
    summary_fp: &str,
    title: &str,
    html: &str,
) -> Result<(), DomainStateError> {
    let value = serde_json::to_string(&StoredPendingSummary {
        title: title.to_string(),
        html: html.to_string(),
    })
    .map_err(|err| DomainStateError::corrupt_state(err.to_string()))?;
    db.execute(
        "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
        params![pending_summary_metadata_key(summary_fp), value, now_iso()],
    )
    .map_err(sql_error)?;
    Ok(())
}

fn read_pending_summary_payload(db: &Connection, summary_fp: &str) -> Option<StoredPendingSummary> {
    let raw: String = db
        .query_row(
            "SELECT value FROM metadata WHERE key = ?1",
            params![pending_summary_metadata_key(summary_fp)],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten()?;
    serde_json::from_str(&raw).ok()
}

fn clear_pending_summary_payload(db: &Connection, summary_fp: &str) {
    let _ = db.execute(
        "DELETE FROM metadata WHERE key = ?1",
        params![pending_summary_metadata_key(summary_fp)],
    );
}

/// Checks whether a summary Live page carrying `summary_fp` was already published onto `dest_key`
/// (e.g. a previous attempt succeeded in `publish_page` but crashed or failed before writing the
/// final page ID into `handoff_imported_items`), so retries adopt it without publishing duplicates.
fn find_existing_published_summary_page(
    root_dir: &Path,
    db: &Connection,
    dest_key: &SessionKey,
    summary_fp: &str,
) -> Option<String> {
    let marker = summary_page_marker(summary_fp);
    let published =
        crate::session_chat_open_questions::read_published_page_ids(db, &dest_key.0, &dest_key.1);
    for page_id in published.into_iter().rev() {
        if crate::visual_pages::stored_page(root_dir, &page_id)
            .is_some_and(|page| page.html.contains(&marker))
        {
            return Some(page_id);
        }
    }
    None
}

fn in_flight_summary_pages() -> &'static std::sync::Mutex<HashSet<String>> {
    static IN_FLIGHT: std::sync::OnceLock<std::sync::Mutex<HashSet<String>>> =
        std::sync::OnceLock::new();
    IN_FLIGHT.get_or_init(Default::default)
}

#[cfg(test)]
pub(crate) fn is_summary_reservation_in_flight(reservation: &str) -> bool {
    in_flight_summary_pages()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .contains(reservation)
}

struct SummaryPageInFlightGuard {
    reservation: String,
}

impl SummaryPageInFlightGuard {
    fn acquire(reservation: String) -> Self {
        in_flight_summary_pages()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(reservation.clone());
        Self { reservation }
    }
}

impl Drop for SummaryPageInFlightGuard {
    fn drop(&mut self) {
        in_flight_summary_pages()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.reservation);
    }
}

#[derive(Clone, Copy)]
enum MovedPageKind {
    Published,
    Linked { awaits_seen: bool },
}

struct PendingPageFileMove {
    page_id: String,
    title: Option<String>,
    tag_remap: HashMap<String, String>,
    kind: MovedPageKind,
}

struct PendingSummaryPage {
    page_title: String,
    raw_html: String,
    summary_fp: String,
    reservation: String,
    base_url: String,
}

fn push_import_warning(result: &mut Option<&mut Value>, msg: String) {
    if let Some(warnings) = result
        .as_deref_mut()
        .and_then(|v| v.get_mut("warnings"))
        .and_then(Value::as_array_mut)
    {
        warnings.push(json!(msg));
    }
}

/// Side effects of a coordinator import that must run strictly after the SQLite write transaction
/// commits (and never while holding `presentation_event_sequence` or `BEGIN IMMEDIATE`): updating
/// in-memory caches and page files under `session_needs_you::write_lock()`, then refreshing
/// open-question records on fresh connections, publishing the reserved summary Live page, and
/// republishing coordinator panels.
#[derive(Default)]
pub(crate) struct ImportPostCommit {
    active: bool,
    source_key: SessionKey,
    dest_key: SessionKey,
    source_ref: String,
    dest_ref: String,
    handoff_id: Option<String>,
    needs_you_source_changed: Option<NeedsYouRecord>,
    needs_you_dest_changed: Option<NeedsYouRecord>,
    page_file_moves: Vec<PendingPageFileMove>,
    form_pages: forms::NewPages,
    put_offs: Vec<PutOff>,
    id_lists_changed: bool,
    repoint_secret_requests: bool,
    repoint_compensated: bool,
    summary_page: Option<PendingSummaryPage>,
    summary_in_flight_guard: Option<SummaryPageInFlightGuard>,
}

impl ImportPostCommit {
    /// Updates serialized post-commit state while the caller still holds
    /// `session_needs_you::write_lock()` (strictly after `presentation_write` has committed and
    /// released `presentation_event_sequence`, with no open SQLite transaction):
    /// - Repoints in-memory `secret_requests` forwarding in exact commit order.
    /// - Acquires the RAII [`SummaryPageInFlightGuard`] immediately on `self`, so even an early
    ///   drop or panic unwind before `apply_after_commit` cannot leak the reservation.
    /// - Applies deferred page-file repoints/tag rewrites before any concurrent `B -> C` import
    ///   can run `discover_active_pages`, compensating in SQLite if `repoint_page_session` fails
    ///   so no page is ever stranded off both Inboxes.
    /// - Updates `session_needs_you` caches.
    pub(crate) fn apply_under_needs_you_lock(
        &mut self,
        state: &AppState,
        db: &Connection,
        mut import_result: Option<&mut Value>,
    ) {
        if !self.active {
            return;
        }
        if self.repoint_secret_requests {
            crate::secret_requests::repoint_coordinator(
                &self.source_key.0,
                &self.source_key.1,
                &self.dest_key.0,
                &self.dest_key.1,
            );
        }
        if self.summary_in_flight_guard.is_none() {
            if let Some(ref pending) = self.summary_page {
                self.summary_in_flight_guard = Some(SummaryPageInFlightGuard::acquire(
                    pending.reservation.clone(),
                ));
            }
        }
        self.form_pages.keep();
        let mut put_offs = std::mem::take(&mut self.put_offs);
        let root_dir = &state.paths.root_dir;
        for entry in &self.page_file_moves {
            match crate::visual_pages::repoint_page_session(
                root_dir,
                &entry.page_id,
                &self.dest_ref,
                &self.source_ref,
            ) {
                Ok(_) => {
                    if let MovedPageKind::Linked { awaits_seen: true } = entry.kind {
                        // Re-assert `OPENED_KEY` after `<id>.json` carries `dest_ref` in case a
                        // background `refresh(dest)` pruned it during the microsecond between
                        // `tx.commit()` and `repoint_page_session`.
                        let _ = crate::coordinators::in_write_transaction(db, |db| {
                            crate::session_chat_open_questions::note_linked_page_on_db(
                                state,
                                db,
                                &self.dest_key.0,
                                &self.dest_key.1,
                                &entry.page_id,
                                true,
                            );
                            Ok(())
                        });
                    }
                    if !entry.tag_remap.is_empty() {
                        if let Err(err) = crate::visual_pages::rewrite_stored_page_tags(
                            root_dir,
                            &entry.page_id,
                            &entry.tag_remap,
                        ) {
                            let msg = match &entry.title {
                                Some(title) => format!(
                                    "Could not rewrite colliding tags on page \"{title}\": {err}"
                                ),
                                None => format!(
                                    "Could not rewrite colliding tags on page {}: {err}",
                                    entry.page_id
                                ),
                            };
                            push_import_warning(&mut import_result, msg);
                        }
                    }
                }
                Err(err) => {
                    let msg = match &entry.title {
                        Some(title) => format!(
                            "Could not repoint page \"{title}\" ({}): {err}",
                            entry.page_id
                        ),
                        None => format!("Could not repoint page {}: {err}", entry.page_id),
                    };
                    push_import_warning(&mut import_result, msg);
                    let linked_awaits_seen = match entry.kind {
                        MovedPageKind::Published => None,
                        MovedPageKind::Linked { awaits_seen } => Some(awaits_seen),
                    };
                    crate::session_chat_open_questions::restore_failed_page_move_on_db(
                        state,
                        db,
                        &self.source_key,
                        &self.dest_key,
                        &entry.page_id,
                        linked_awaits_seen,
                    );
                    let (back, moved) = put_offs
                        .into_iter()
                        .partition(|put_off| put_off.id == entry.page_id);
                    put_offs = moved;
                    put_off_after_commit(state, db, &self.source_key, back);
                    self.repoint_compensated = true;
                }
            }
        }
        // Again, now that the pages' records name the new coordinator: a refresh between the commit
        // and that took them for somebody else's and may have dropped their For later.
        put_off_after_commit(state, db, &self.dest_key, put_offs);
        if let Some(ref rec) = self.needs_you_source_changed {
            crate::session_needs_you::notify_changed_without_delta(
                state,
                db,
                &self.source_key.0,
                &self.source_key.1,
                rec,
            );
        }
        if let Some(ref rec) = self.needs_you_dest_changed {
            crate::session_needs_you::notify_changed_without_delta(
                state,
                db,
                &self.dest_key.0,
                &self.dest_key.1,
                rec,
            );
        }
    }

    /// Runs post-commit effects with no transaction, no `presentation_event_sequence`, and no
    /// `session_needs_you::write_lock()` held so secondary DB opens (`refresh`, `publish_page`)
    /// cannot self-deadlock against `BEGIN IMMEDIATE`.
    pub(crate) fn apply_after_commit(
        mut self,
        state: &Arc<AppState>,
        db: &Connection,
        repository: &DomainRepository<'_>,
        mut import_result: Option<&mut Value>,
    ) {
        if !self.active {
            return;
        }
        super::remote_threads::note_remote_threads_written();
        after_work_items_committed(db, &[&self.source_key, &self.dest_key]);
        crate::server::session_change_committed(
            state,
            repository,
            &self.source_key.0,
            &self.source_key.1,
        );
        crate::server::session_change_committed(
            state,
            repository,
            &self.dest_key.0,
            &self.dest_key.1,
        );
        if self.id_lists_changed {
            crate::session_chat_open_questions::emit_id_list_changed(
                state,
                db,
                &self.source_key.0,
                &self.source_key.1,
            );
            crate::session_chat_open_questions::emit_id_list_changed(
                state,
                db,
                &self.dest_key.0,
                &self.dest_key.1,
            );
            let _ = crate::session_chat_open_questions::published_page_tags(
                &state.paths.root_dir,
                db,
                &self.source_key,
            );
            let _ = crate::session_chat_open_questions::published_page_tags(
                &state.paths.root_dir,
                db,
                &self.dest_key,
            );
        }
        crate::session_chat_open_questions::refresh(
            state,
            &self.source_key.0,
            &self.source_key.1,
            None,
        );
        crate::session_chat_open_questions::refresh(
            state,
            &self.dest_key.0,
            &self.dest_key.1,
            None,
        );
        crate::session_chat_resources::mark_changed();
        for end in snooze_ends(db, repository, &self.dest_key) {
            crate::session_snoozed_waits::wake_at(&self.dest_key.0, &self.dest_key.1, end);
        }
        if self.repoint_compensated {
            let _ = crate::server::schedule_presentation_session_delta(
                state,
                db,
                repository,
                &self.source_key.0,
                &self.source_key.1,
            );
            let _ = crate::server::schedule_presentation_session_delta(
                state,
                db,
                repository,
                &self.dest_key.0,
                &self.dest_key.1,
            );
        }
        if let Some(pending) = self.summary_page.take() {
            // Keep the guard acquired in `apply_under_needs_you_lock` alive until publication and
            // DB reconciliation finish (falling back to acquiring here if a caller bypassed
            // `apply_under_needs_you_lock`).
            let _in_flight_guard = self
                .summary_in_flight_guard
                .take()
                .unwrap_or_else(|| SummaryPageInFlightGuard::acquire(pending.reservation.clone()));
            let published_result: Result<(String, bool), String> = if let Some(existing_id) =
                find_existing_published_summary_page(
                    &state.paths.root_dir,
                    db,
                    &self.dest_key,
                    &pending.summary_fp,
                ) {
                Ok((existing_id, true))
            } else {
                match crate::visual_pages::prepare_written_page(&pending.raw_html) {
                    Ok(prepared) => match crate::visual_pages::publish_page(
                        state,
                        &pending.page_title,
                        &prepared,
                        Some(&self.dest_ref),
                        None,
                        true,
                    ) {
                        Ok(page_id) => Ok((page_id, false)),
                        Err(err) => Err(format!("Could not publish summary Live page: {err:?}")),
                    },
                    Err(err) => Err(format!("Could not prepare summary Live page: {err}")),
                }
            };
            match published_result {
                Ok((page_id, reused)) => {
                    // Only clear the saved pending payload once the final page ID commits to
                    // `handoff_imported_items`. If recording fails, keep `pending:<uuid>` so the
                    // next retry reconciles `page_id` via `find_existing_published_summary_page`
                    // without publishing a duplicate.
                    match record_imported_item(
                        db,
                        &self.source_key,
                        &self.dest_key,
                        "summary_page",
                        &pending.summary_fp,
                        &page_id,
                        self.handoff_id.as_deref(),
                    ) {
                        Ok(()) => clear_pending_summary_payload(db, &pending.summary_fp),
                        Err(err) => push_import_warning(
                            &mut import_result,
                            format!("Could not record summary Live page id: {}", err.message),
                        ),
                    }
                    let url = format!("{}/visual/{page_id}", pending.base_url);
                    if let Some(result) = import_result.as_deref_mut() {
                        let mut page_json = json!({
                            "id": page_id,
                            "title": pending.page_title,
                            "url": url,
                        });
                        if reused {
                            page_json["reused"] = json!(true);
                        }
                        result["summaryPage"] = page_json;
                    }
                }
                Err(msg) => {
                    // Keep `pending:<uuid>` and `pendingImportSummary:<fp>` intact so the next
                    // retry/resume (even with `total_moved == 0`) publishes the real saved summary.
                    push_import_warning(&mut import_result, msg);
                }
            }
        }
        for (pid, sid) in refresh_coordinator_panels(db, repository) {
            crate::server::republish_session_chat(state, &pid, &sid);
            if (pid.as_str(), sid.as_str())
                != (self.source_key.0.as_str(), self.source_key.1.as_str())
                && (pid.as_str(), sid.as_str())
                    != (self.dest_key.0.as_str(), self.dest_key.1.as_str())
            {
                let _ = crate::server::schedule_presentation_session_delta(
                    state, db, repository, &pid, &sid,
                );
            }
        }
    }
}

fn put_off_after_commit(
    state: &AppState,
    db: &Connection,
    key: &SessionKey,
    put_offs: Vec<PutOff>,
) {
    let _ = crate::coordinators::in_write_transaction(db, |db| {
        crate::session_chat_open_questions::put_off_here(state, db, &key.0, &key.1, &put_offs)
            .map_err(|error| DomainStateError::corrupt_state(error.to_string()))
    });
}

/// Executes (or previews, when `options.dry_run` is true) importing open work from `source_key`
/// into `dest_key`.
///
/// Lock order for writes: `session_needs_you::write_lock()` -> `presentation_event_sequence` ->
/// SQLite `BEGIN IMMEDIATE` (via `presentation_write`), matching `presentation_write` and
/// `session_needs_you` so concurrent updates cannot invert locks, and publishing all events only
/// after commit succeeds.
pub(crate) fn run_coordinator_import(
    state: &Arc<AppState>,
    db: &Connection,
    repository: &DomainRepository<'_>,
    source_key: &SessionKey,
    dest_key: &SessionKey,
    options: &ImportOptions,
) -> Result<(Value, Option<OldCoordinatorNote>, Vec<MovedRemoteThread>), DomainStateError> {
    if options.dry_run {
        if let Ok(Some(source_session)) = repository.get_session(&source_key.0, &source_key.1) {
            crate::session_chat_open_questions::refresh_live_transcript(&source_session);
        }
        let (result, old_note, moved_remote, _) = run_coordinator_import_in_transaction(
            state, db, repository, source_key, dest_key, options, None, None,
        )?;
        return Ok((result, old_note, moved_remote));
    }
    // Ahead of the locks, since a chat nobody read yet is read whole.
    crate::session_chat_open_questions::index_only(state, &source_key.0, &source_key.1);
    debug_assert!(
        db.is_autocommit(),
        "call run_coordinator_import_in_transaction when already inside a transaction"
    );
    let needs_you_lock = crate::session_needs_you::write_lock();
    let threads_guard = super::records::CoordinatorThreadsWriteGuard::new();
    let remote_threads_guard = super::remote_threads::RemoteThreadsWriteGuard::new();
    let (mut result, old_note, moved_remote, mut post_commit) =
        crate::server::presentation_write(state, db, |events| {
            run_coordinator_import_in_transaction(
                state,
                db,
                repository,
                source_key,
                dest_key,
                options,
                Some(events),
                Some(&needs_you_lock),
            )
        })?;
    drop(threads_guard);
    drop(remote_threads_guard);
    post_commit.apply_under_needs_you_lock(state, db, Some(&mut result));
    drop(needs_you_lock);
    post_commit.apply_after_commit(state, db, repository, Some(&mut result));
    Ok((result, old_note, moved_remote))
}

/// Runs coordinator import inside a caller-owned `presentation_write` transaction (or read-only
/// when `options.dry_run` is true). For writes, the caller MUST hold
/// `session_needs_you::write_lock()` acquired before `presentation_write`, and MUST run the
/// returned [`ImportPostCommit`] strictly after the transaction commits.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_coordinator_import_in_transaction(
    state: &Arc<AppState>,
    db: &Connection,
    repository: &DomainRepository<'_>,
    source_key: &SessionKey,
    dest_key: &SessionKey,
    options: &ImportOptions,
    mut events: Option<&mut crate::server::PresentationBatch>,
    needs_you_lock: Option<&std::sync::MutexGuard<'_, ()>>,
) -> Result<
    (
        Value,
        Option<OldCoordinatorNote>,
        Vec<MovedRemoteThread>,
        ImportPostCommit,
    ),
    DomainStateError,
> {
    if !options.dry_run {
        debug_assert!(!db.is_autocommit());
        debug_assert!(
            needs_you_lock.is_some(),
            "session_needs_you::write_lock() must be acquired before presentation_write"
        );
    }
    if source_key == dest_key {
        return Err(DomainStateError::bad_request(
            "Source and destination coordinators are the same session.",
        ));
    }
    if !options.dry_run {
        for key in [source_key, dest_key] {
            crate::coordinator_move::refuse_away(db, key)?;
        }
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
    if !options.allow_v1_dest_on_cancel && !is_coordinator_v2(db, dest_key) {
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
    let source_is_v2 = is_coordinator_v2(db, source_key);
    let source_version = if source_is_v2 { "v2" } else { "v1" };
    let carry_v2 = options.carry_v2_state && source_is_v2;
    let merge_main =
        !carry_v2 && options.merge_into_main && source_is_v2 && source_key.0 == dest_key.0;
    let preserve_numbers = options.preserve_work_numbers && source_is_v2;
    let automations_move_on_commit = options.automations_move_on_commit && source_is_v2;
    let now = now_iso();
    let root_dir = &state.paths.root_dir;
    let base_url = format!("http://127.0.0.1:{}", state.metadata.port);

    // Build shared Q-tag state from every tag already used on the destination so moved tags are
    // preserved verbatim when free and remapped consistently across asks, waits, to-dos, forms,
    // and Live pages when colliding.
    let mut tag_state = build_dest_tag_state(root_dir, db, dest_key, options.cancel_restore)?;
    // Every question that waits keeps its number or gets its new one here, before the work items
    // that wait on it move, and before a question without a number takes one.
    let source_resources =
        crate::session_chat_resources::read_entries(db, &source_key.0, &source_key.1);
    let source_removed: HashSet<String> =
        crate::session_chat_open_questions::read_removed_page_ids(db, &source_key.0, &source_key.1)
            .into_iter()
            .map(|id| id.to_ascii_lowercase())
            .collect();
    let (mut open_forms, known_forms) =
        crate::session_chat_open_questions::open_forms(state, db, &source_session)
            .unwrap_or_default();
    open_forms.retain(|open| !source_removed.contains(&open.form.id.to_ascii_lowercase()));
    let form_tags = (open_forms.iter())
        .flat_map(|open| &open.form.questions)
        .map(|question| &question.tag);
    let listed_tags = (source_resources.iter())
        .filter(|entry| entry.status == "waiting" && !known_forms.contains(&entry.id))
        .filter(|entry| !source_removed.contains(&entry.id.to_ascii_lowercase()))
        .flat_map(|entry| &entry.tags);
    for tag in form_tags.chain(listed_tags) {
        tag_state.assign(tag);
    }
    let dest_todos = NeedsYouRecord::of(&dest_session).open;
    for item in &NeedsYouRecord::of(&source_session).open {
        match dest_todos.iter().find(|known| asks_the_same(known, item)) {
            Some(known) => tag_state.same_as(&item.tag, &known.tag),
            None => {
                tag_state.assign(&item.tag);
            }
        }
    }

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
                let _ = write_work_item_row(db, source_key, &closed);
            }
        }
    }

    // 1. Move open coming Live pages FIRST so dropping source work items cannot cause
    //    `prune_finished_coming_pages` to discard pending pages.
    let moved_coming_pages = transfer_open_coming_pages(db, source_key, dest_key, options.dry_run)?;

    // 2. Transfer open work items (including finished items that still hold open asks, plus any
    //    `for_thread` pins holding open asks) via the shared `transfer_items_with_exclusions_and_numbers`.
    //    During `cancel_restore`, `restore_transferred_items_on_cancel` restores items directly
    //    after this pass using the saved `itemNumberMap` and `tag_state.remap`.
    let transfer_outcome = if options.cancel_restore {
        super::work_requests::TransferOutcome::default()
    } else {
        transfer_items_with_exclusions_and_numbers(
            db,
            source_key,
            dest_key,
            &[],
            true,
            options.dry_run,
            &skip_shipped_later_nums,
            &mut tag_state,
            &now,
            preserve_numbers,
            carry_v2 || merge_main,
        )?
    };
    let finished_active_left = source_all_items
        .iter()
        .filter(|it| {
            it.dropped_at.is_none()
                && (it.finished_at.is_some() || it.status == "finished")
                && !transfer_outcome.num_map.contains_key(&it.number)
        })
        .count();
    let finished_archived_left = list_archived_items(db, source_key)?.len();
    let finished_work_left_behind = finished_active_left + finished_archived_left;
    let numbers_preserved = transfer_outcome.numbers_preserved;
    let item_outcomes_moved = transfer_outcome.item_outcomes_moved;
    let item_outcomes_skipped = transfer_outcome.item_outcomes_skipped;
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

    // Unlike a one-off import, a verified handoff also transfers requests
    // waiting for triage. Reserve numbers above table and inline references.
    let mut moved_requests = Vec::new();
    let skipped_unlinked_requests = if options.handoff_id.is_some() {
        use super::work_requests::{
            list_user_requests, request_number_of, skip_user_request, unlinked_user_requests,
        };
        let mut next = list_user_requests(db, dest_key)?
            .iter()
            .map(|r| r.number)
            .chain(
                dest_all_items
                    .iter()
                    .flat_map(|it| it.requests.iter())
                    .filter_map(|r| request_number_of(&r.id)),
            )
            .max()
            .unwrap_or(0);
        for req in unlinked_user_requests(db, source_key, &source_all_items) {
            next = if !options.dry_run {
                let assigned = super::work_requests::insert_new_user_request(
                    db,
                    dest_key,
                    &req.text,
                    &req.created_at,
                    next + 1,
                )?;
                let target = format!("{dest_ref}:R{assigned}");
                skip_user_request(
                    db,
                    source_key,
                    req.number,
                    &format!("Transferred to {target}"),
                    &now,
                )?;
                assigned
            } else {
                next + 1
            };
            let target = format!("{dest_ref}:R{next}");
            moved_requests.push(ReceiptEntry {
                kind: "userRequest".into(),
                id: req.reference(),
                title: format!("Pending request R{}", req.number),
                state: Some("open".into()),
                reason: "pendingTriage".into(),
                owner: dest_ref.clone(),
                recoverable: true,
                target_ref: Some(target),
            });
        }
        0
    } else if !options.dry_run {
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

    let threads::Transfer {
        mut receipt,
        moved_threads,
        moved_approvals,
        skipped_sleeping_threads,
        left_resolved_or_closed_count,
        mut warnings,
        moved_remote_threads,
    } = threads::transfer(
        db,
        repository,
        server_id,
        source_key,
        dest_key,
        &attached_threads,
        options,
        &now,
    )?;
    receipt.moved.extend(moved_requests);

    // 4. For v2 -> v2 handoff (`carry_v2`), copy goal, instructions, memory notes, standing rules,
    //    and Control panel settings while keeping the source intact until commit.
    //    For a project's main v2 coordinator importing another v2 coordinator of the same project
    //    (`merge_main`; CDXC:Coordinators 2026-12-29 DECISION), keep the main coordinator's own
    //    goal and Control panel settings while adding the other's goal, instructions, memory notes,
    //    and standing rules, each attributed with where it came from and deduplicated.
    //    For v1 -> v2 or non-main imports, only plan reminder-type memory notes (never rules/instructions).
    let mut v2_goal_moved = false;
    let mut v2_instructions_moved = false;
    let mut v2_memory_notes_moved = 0usize;
    let mut v2_standing_rules_moved = 0usize;
    let mut v2_control_settings_moved = false;
    let mut v2_state_moved_entries = 0usize;
    let mut merged_goal_added = false;
    let mut merged_instructions_added = false;
    let mut merged_memory_notes_added = 0usize;
    let mut merged_standing_rules_added = 0usize;
    let mut merged_state_entries = 0usize;
    let mut extra_left_behind_lines: Vec<String> = Vec::new();
    let (reminder_plans, memory_rules_skipped) = if carry_v2 {
        let mut dest_coord = _dest_coord.clone();
        let mut dest_dirty = false;
        let hid = options.handoff_id.as_deref();

        // Goal
        if !source_coord.goal.trim().is_empty() {
            let fp = handoff_item_fingerprint(&["v2_goal", source_coord.goal.trim()]);
            if find_imported_item(db, source_key, dest_key, "v2_goal", &fp).is_some()
                || dest_coord.goal.trim() == source_coord.goal.trim()
            {
                v2_goal_moved = true;
                receipt.already_owned.push(ReceiptEntry {
                    kind: "goal".to_string(),
                    id: "coordinatorGoal".to_string(),
                    title: "Coordinator goal".to_string(),
                    state: Some("copied".to_string()),
                    reason: "alreadyTransferred".to_string(),
                    owner: dest_ref.clone(),
                    recoverable: false,
                    target_ref: Some(dest_ref.clone()),
                });
            } else if options.fill_only_empty_v2_state && !dest_coord.goal.trim().is_empty() {
                // Keep existing `--to` target's own goal; `skippedPolicy` lists source's goal
                // under Left behind automatically because `v2_goal_moved` stays false.
            } else {
                v2_goal_moved = true;
                v2_state_moved_entries += 1;
                if !options.dry_run {
                    dest_coord.goal = source_coord.goal.clone();
                    dest_dirty = true;
                    record_imported_item(db, source_key, dest_key, "v2_goal", &fp, &dest_ref, hid)?;
                }
                receipt.moved.push(ReceiptEntry {
                    kind: "goal".to_string(),
                    id: "coordinatorGoal".to_string(),
                    title: "Coordinator goal".to_string(),
                    state: Some("copied".to_string()),
                    reason: "v2HandoffState".to_string(),
                    owner: dest_ref.clone(),
                    recoverable: true,
                    target_ref: Some(dest_ref.clone()),
                });
            }
        }

        // Standing instructions
        if !source_coord.instructions.trim().is_empty() {
            let fp =
                handoff_item_fingerprint(&["v2_instructions", source_coord.instructions.trim()]);
            if find_imported_item(db, source_key, dest_key, "v2_instructions", &fp).is_some()
                || dest_coord.instructions.trim() == source_coord.instructions.trim()
            {
                v2_instructions_moved = true;
                receipt.already_owned.push(ReceiptEntry {
                    kind: "instructions".to_string(),
                    id: "standingInstructions".to_string(),
                    title: format!(
                        "Standing instructions ({} chars)",
                        source_coord.instructions.trim().chars().count()
                    ),
                    state: Some("copied".to_string()),
                    reason: "alreadyTransferred".to_string(),
                    owner: dest_ref.clone(),
                    recoverable: false,
                    target_ref: Some(dest_ref.clone()),
                });
            } else if options.fill_only_empty_v2_state && !dest_coord.instructions.trim().is_empty()
            {
                // Keep existing `--to` target's own standing instructions; `skippedPolicy` lists
                // source's instructions under Left behind automatically.
            } else {
                v2_instructions_moved = true;
                v2_state_moved_entries += 1;
                if !options.dry_run {
                    dest_coord.instructions = source_coord.instructions.clone();
                    dest_dirty = true;
                    record_imported_item(
                        db,
                        source_key,
                        dest_key,
                        "v2_instructions",
                        &fp,
                        &dest_ref,
                        hid,
                    )?;
                }
                receipt.moved.push(ReceiptEntry {
                    kind: "instructions".to_string(),
                    id: "standingInstructions".to_string(),
                    title: format!(
                        "Standing instructions ({} chars)",
                        source_coord.instructions.trim().chars().count()
                    ),
                    state: Some("copied".to_string()),
                    reason: "v2HandoffState".to_string(),
                    owner: dest_ref.clone(),
                    recoverable: true,
                    target_ref: Some(dest_ref.clone()),
                });
            }
        }

        // All memory notes (deduplicated)
        for (idx, note) in source_coord.memory.iter().enumerate() {
            let trimmed = note.text.trim();
            if trimmed.is_empty() {
                continue;
            }
            let fp = handoff_item_fingerprint(&["v2_memory_note", trimmed]);
            if find_imported_item(db, source_key, dest_key, "v2_memory_note", &fp).is_some()
                || dest_coord
                    .memory
                    .iter()
                    .any(|m| m.text.trim().eq_ignore_ascii_case(trimmed))
            {
                receipt.already_owned.push(ReceiptEntry {
                    kind: "memoryNote".to_string(),
                    id: format!("memory:{}", idx + 1),
                    title: trimmed.chars().take(90).collect(),
                    state: Some("copied".to_string()),
                    reason: "alreadyTransferred".to_string(),
                    owner: dest_ref.clone(),
                    recoverable: false,
                    target_ref: Some(dest_ref.clone()),
                });
                continue;
            }
            v2_memory_notes_moved += 1;
            v2_state_moved_entries += 1;
            if !options.dry_run {
                let new_id =
                    super::records::allocate_memory_note_id(db, dest_key, &dest_coord.memory);
                dest_coord
                    .memory
                    .push(super::records::CoordinatorMemoryNote {
                        id: new_id,
                        text: note.text.clone(),
                        created_at: note.created_at.clone(),
                        until: note.until.clone(),
                        for_release: note.for_release.clone(),
                    });
                dest_dirty = true;
                record_imported_item(
                    db,
                    source_key,
                    dest_key,
                    "v2_memory_note",
                    &fp,
                    &dest_ref,
                    hid,
                )?;
            }
            receipt.moved.push(ReceiptEntry {
                kind: "memoryNote".to_string(),
                id: format!("memory:{}", idx + 1),
                title: trimmed.chars().take(90).collect(),
                state: Some("copied".to_string()),
                reason: "v2HandoffState".to_string(),
                owner: dest_ref.clone(),
                recoverable: true,
                target_ref: Some(dest_ref.clone()),
            });
        }
        if dest_dirty && !options.dry_run {
            write_coordinator(db, &dest_coord)?;
        }

        // Standing rules (unconfirmed stay unconfirmed, confirm_tag cleared for new chat)
        let (rules_copied, rules_fp) = super::standing_rules::copy_standing_rules_for_handoff(
            db,
            source_key,
            dest_key,
            options.dry_run,
        )?;
        if !rules_fp.is_empty() {
            let already =
                find_imported_item(db, source_key, dest_key, "v2_standing_rules", &rules_fp)
                    .is_some();
            if already || rules_copied == 0 {
                receipt.already_owned.push(ReceiptEntry {
                    kind: "standingRule".to_string(),
                    id: "standingRules".to_string(),
                    title: "Coordinator standing rules".to_string(),
                    state: Some("copied".to_string()),
                    reason: "alreadyTransferred".to_string(),
                    owner: dest_ref.clone(),
                    recoverable: false,
                    target_ref: Some(dest_ref.clone()),
                });
            } else {
                v2_standing_rules_moved = rules_copied;
                v2_state_moved_entries += rules_copied;
                if !options.dry_run {
                    record_imported_item(
                        db,
                        source_key,
                        dest_key,
                        "v2_standing_rules",
                        &rules_fp,
                        &dest_ref,
                        hid,
                    )?;
                }
                receipt.moved.push(ReceiptEntry {
                    kind: "standingRule".to_string(),
                    id: "standingRules".to_string(),
                    title: format!("Standing rules ({})", plural(rules_copied, "rule")),
                    state: Some("copied".to_string()),
                    reason: "v2HandoffState".to_string(),
                    owner: dest_ref.clone(),
                    recoverable: true,
                    target_ref: Some(dest_ref.clone()),
                });
            }
        }

        // Control panel settings (config + direct switch history): check fingerprint BEFORE
        // copying so a second transfer/resume never overwrites edits made in the successor, and on
        // an existing `--to` target keep its own settings when already customized.
        if let Some(control_fp) = super::control::handoff_fingerprint(db, source_key)? {
            if find_imported_item(db, source_key, dest_key, "v2_control_settings", &control_fp)
                .is_some()
            {
                v2_control_settings_moved = true;
                receipt.already_owned.push(ReceiptEntry {
                    kind: "controlSettings".to_string(),
                    id: "controlSettings".to_string(),
                    title: "Control panel settings".to_string(),
                    state: Some("copied".to_string()),
                    reason: "alreadyTransferred".to_string(),
                    owner: dest_ref.clone(),
                    recoverable: false,
                    target_ref: Some(dest_ref.clone()),
                });
            } else if options.fill_only_empty_v2_state
                && super::control::has_custom_config(db, dest_key)
            {
                // Existing `--to` target keeps its own Control panel settings; `skippedPolicy`
                // reports source's settings under Left behind.
            } else {
                let (had_control, _) =
                    super::control::copy_for_handoff(db, source_key, dest_key, options.dry_run)?;
                if had_control {
                    v2_control_settings_moved = true;
                    v2_state_moved_entries += 1;
                    if !options.dry_run {
                        record_imported_item(
                            db,
                            source_key,
                            dest_key,
                            "v2_control_settings",
                            &control_fp,
                            &dest_ref,
                            hid,
                        )?;
                    }
                    receipt.moved.push(ReceiptEntry {
                        kind: "controlSettings".to_string(),
                        id: "controlSettings".to_string(),
                        title: "Control panel settings".to_string(),
                        state: Some("copied".to_string()),
                        reason: "v2HandoffState".to_string(),
                        owner: dest_ref.clone(),
                        recoverable: true,
                        target_ref: Some(dest_ref.clone()),
                    });
                }
            }
        }

        (Vec::new(), 0)
    } else if merge_main {
        let mut dest_coord = _dest_coord.clone();
        let mut dest_dirty = false;
        let hid = options.handoff_id.as_deref();
        let clean_title = super::standing_rules::sanitize_attribution_title(&source_title);
        let title_label = if clean_title.is_empty() {
            source_key.1.as_str()
        } else {
            clean_title.as_str()
        };
        let full_attr = format!("From \"{title_label}\" ({source_ref})");
        let short_attr = format!("From {}", source_key.1);

        // Source's goal is added whole with attribution (main keeps its own goal untouched).
        // Never shortened: tries full prefix, then short prefix; leaves behind whole if neither fits.
        if !source_coord.goal.trim().is_empty() {
            let trimmed_goal = source_coord.goal.trim();
            let fp = handoff_item_fingerprint(&["main_merge_goal", &source_ref, trimmed_goal]);
            let full_goal_prefix = format!("[{full_attr} — Goal] ");
            let short_goal_prefix = format!("[{short_attr} — Goal] ");
            let already_present =
                find_imported_item(db, source_key, dest_key, "main_merge_goal", &fp).is_some()
                    || dest_coord
                        .instructions
                        .contains(&format!("{full_goal_prefix}{trimmed_goal}"))
                    || dest_coord
                        .instructions
                        .contains(&format!("{short_goal_prefix}{trimmed_goal}"))
                    || dest_coord.memory.iter().any(|m| {
                        m.text
                            .contains(&format!("{full_goal_prefix}{trimmed_goal}"))
                            || m.text
                                .contains(&format!("{short_goal_prefix}{trimmed_goal}"))
                    });
            if already_present {
                merged_goal_added = true;
                receipt.already_owned.push(ReceiptEntry {
                    kind: "goal".to_string(),
                    id: "coordinatorGoal".to_string(),
                    title: format!("Goal from {source_title}"),
                    state: Some("merged".to_string()),
                    reason: "alreadyTransferred".to_string(),
                    owner: dest_ref.clone(),
                    recoverable: false,
                    target_ref: Some(dest_ref.clone()),
                });
            } else {
                let instr_chars = dest_coord.instructions.chars().count();
                let sep_len = if dest_coord.instructions.trim().is_empty() {
                    0
                } else {
                    2
                };
                let instr_avail = super::records::COORDINATOR_INSTRUCTIONS_MAX_CHARS
                    .saturating_sub(instr_chars + sep_len);
                if let Some(goal_line) = super::standing_rules::fit_with_attribution(
                    &full_goal_prefix,
                    &short_goal_prefix,
                    trimmed_goal,
                    instr_avail,
                ) {
                    merged_goal_added = true;
                    merged_state_entries += 1;
                    if !dest_coord.instructions.trim().is_empty() {
                        dest_coord.instructions.push_str("\n\n");
                    }
                    dest_coord.instructions.push_str(&goal_line);
                    dest_dirty = true;
                    if !options.dry_run {
                        record_imported_item(
                            db,
                            source_key,
                            dest_key,
                            "main_merge_goal",
                            &fp,
                            &dest_ref,
                            hid,
                        )?;
                    }
                    receipt.moved.push(ReceiptEntry {
                        kind: "goal".to_string(),
                        id: "coordinatorGoal".to_string(),
                        title: format!("Goal from {source_title}"),
                        state: Some("merged".to_string()),
                        reason: "mainCoordinatorMerge".to_string(),
                        owner: dest_ref.clone(),
                        recoverable: true,
                        target_ref: Some(dest_ref.clone()),
                    });
                } else if dest_coord.memory.len() < super::records::COORDINATOR_MEMORY_MAX_NOTES {
                    if let Some(note_text) = super::standing_rules::fit_with_attribution(
                        &full_goal_prefix,
                        &short_goal_prefix,
                        trimmed_goal,
                        super::records::COORDINATOR_MEMORY_NOTE_MAX_CHARS,
                    ) {
                        merged_goal_added = true;
                        merged_state_entries += 1;
                        let new_id = if options.dry_run {
                            format!("M{}", dest_coord.memory.len() + 1)
                        } else {
                            super::records::allocate_memory_note_id(
                                db,
                                dest_key,
                                &dest_coord.memory,
                            )
                        };
                        dest_coord
                            .memory
                            .push(super::records::CoordinatorMemoryNote {
                                id: new_id,
                                text: note_text,
                                created_at: now.clone(),
                                until: None,
                                for_release: None,
                            });
                        dest_dirty = true;
                        if !options.dry_run {
                            record_imported_item(
                                db,
                                source_key,
                                dest_key,
                                "main_merge_goal",
                                &fp,
                                &dest_ref,
                                hid,
                            )?;
                        }
                        receipt.moved.push(ReceiptEntry {
                            kind: "goal".to_string(),
                            id: "coordinatorGoal".to_string(),
                            title: format!("Goal from {source_title} (added as memory note)"),
                            state: Some("merged".to_string()),
                            reason: "mainCoordinatorMerge".to_string(),
                            owner: dest_ref.clone(),
                            recoverable: true,
                            target_ref: Some(dest_ref.clone()),
                        });
                    } else {
                        let msg = format!(
                            "Goal from \"{source_title}\" stayed behind whole (did not fit within instructions or memory note limits without cutting text)."
                        );
                        extra_left_behind_lines.push(msg.clone());
                        warnings.push(msg);
                        receipt.skipped.push(ReceiptEntry {
                            kind: "goal".to_string(),
                            id: "coordinatorGoal".to_string(),
                            title: format!("Goal from {source_title} (too long with attribution)"),
                            state: Some("skipped".to_string()),
                            reason: "goalTooLongWithAttribution".to_string(),
                            owner: source_ref.clone(),
                            recoverable: true,
                            target_ref: None,
                        });
                    }
                } else {
                    let msg = format!(
                        "Goal from \"{source_title}\" stayed behind whole (instructions and memory limits are full)."
                    );
                    extra_left_behind_lines.push(msg.clone());
                    warnings.push(msg);
                    receipt.skipped.push(ReceiptEntry {
                        kind: "goal".to_string(),
                        id: "coordinatorGoal".to_string(),
                        title: format!("Goal from {source_title} (limits full)"),
                        state: Some("skipped".to_string()),
                        reason: "goalLimitReached".to_string(),
                        owner: source_ref.clone(),
                        recoverable: true,
                        target_ref: None,
                    });
                }
            }
        }

        // Source's standing instructions are appended whole with attribution (never cut).
        if !source_coord.instructions.trim().is_empty() {
            let trimmed_instr = source_coord.instructions.trim();
            let fp =
                handoff_item_fingerprint(&["main_merge_instructions", &source_ref, trimmed_instr]);
            let full_header = format!("[{full_attr} — Instructions]\n");
            let short_header = format!("[{short_attr} — Instructions]\n");
            let exact_already =
                find_imported_item(db, source_key, dest_key, "main_merge_instructions", &fp)
                    .is_some()
                    || dest_coord
                        .instructions
                        .contains(&format!("{full_header}{trimmed_instr}"))
                    || dest_coord
                        .instructions
                        .contains(&format!("{short_header}{trimmed_instr}"));
            let earlier_header_present = dest_coord.instructions.contains(&full_header)
                || dest_coord.instructions.contains(&short_header);
            if exact_already {
                merged_instructions_added = true;
                receipt.already_owned.push(ReceiptEntry {
                    kind: "instructions".to_string(),
                    id: "standingInstructions".to_string(),
                    title: format!(
                        "Standing instructions from {source_title} ({} chars)",
                        trimmed_instr.chars().count()
                    ),
                    state: Some("merged".to_string()),
                    reason: "alreadyTransferred".to_string(),
                    owner: dest_ref.clone(),
                    recoverable: false,
                    target_ref: Some(dest_ref.clone()),
                });
            } else if earlier_header_present {
                // Source's instructions changed after an earlier import: do not silently pretend
                // they are already transferred, and do not overwrite/duplicate — report clearly.
                let msg = format!(
                    "Standing instructions from \"{source_title}\" changed since an earlier import and stayed behind (not overwritten)."
                );
                extra_left_behind_lines.push(msg.clone());
                warnings.push(msg);
                receipt.skipped.push(ReceiptEntry {
                    kind: "instructions".to_string(),
                    id: "standingInstructions".to_string(),
                    title: format!(
                        "Standing instructions from {source_title} changed since earlier import"
                    ),
                    state: Some("skipped".to_string()),
                    reason: "sourceInstructionsChangedAfterEarlierImport".to_string(),
                    owner: source_ref.clone(),
                    recoverable: true,
                    target_ref: None,
                });
            } else {
                let current_len = dest_coord.instructions.chars().count();
                let sep_len = if dest_coord.instructions.trim().is_empty() {
                    0
                } else {
                    2
                };
                let avail = super::records::COORDINATOR_INSTRUCTIONS_MAX_CHARS
                    .saturating_sub(current_len + sep_len);
                if let Some(to_append) = super::standing_rules::fit_with_attribution(
                    &full_header,
                    &short_header,
                    trimmed_instr,
                    avail,
                ) {
                    merged_instructions_added = true;
                    merged_state_entries += 1;
                    if !dest_coord.instructions.trim().is_empty() {
                        dest_coord.instructions.push_str("\n\n");
                    }
                    dest_coord.instructions.push_str(&to_append);
                    dest_dirty = true;
                    if !options.dry_run {
                        record_imported_item(
                            db,
                            source_key,
                            dest_key,
                            "main_merge_instructions",
                            &fp,
                            &dest_ref,
                            hid,
                        )?;
                    }
                    receipt.moved.push(ReceiptEntry {
                        kind: "instructions".to_string(),
                        id: "standingInstructions".to_string(),
                        title: format!(
                            "Standing instructions from {source_title} ({} chars)",
                            trimmed_instr.chars().count()
                        ),
                        state: Some("merged".to_string()),
                        reason: "mainCoordinatorMerge".to_string(),
                        owner: dest_ref.clone(),
                        recoverable: true,
                        target_ref: Some(dest_ref.clone()),
                    });
                } else {
                    let msg = format!(
                        "Standing instructions from \"{source_title}\" ({} chars) stayed behind whole because they did not fit within the {} char instructions limit.",
                        trimmed_instr.chars().count(),
                        super::records::COORDINATOR_INSTRUCTIONS_MAX_CHARS
                    );
                    extra_left_behind_lines.push(msg.clone());
                    warnings.push(msg);
                    receipt.skipped.push(ReceiptEntry {
                        kind: "instructions".to_string(),
                        id: "standingInstructions".to_string(),
                        title: format!(
                            "Standing instructions from {source_title} did not fit whole"
                        ),
                        state: Some("skipped".to_string()),
                        reason: "instructionsTooLong".to_string(),
                        owner: source_ref.clone(),
                        recoverable: true,
                        target_ref: None,
                    });
                }
            }
        }

        // Source's memory notes are added whole with attribution (never cut) and deduplicated so
        // the same note is never added twice. In-memory `dest_coord` is updated during dry_run too
        // so cap checks match the real run.
        let full_note_prefix = format!("[{full_attr}] ");
        let short_note_prefix = format!("[{short_attr}] ");
        let mut memory_notes_skipped_cap = 0usize;
        let mut memory_notes_skipped_long = 0usize;
        for (idx, note) in source_coord.memory.iter().enumerate() {
            let trimmed = note.text.trim();
            if trimmed.is_empty() {
                continue;
            }
            let base_text = super::standing_rules::strip_from_attribution(trimmed);
            let fp = handoff_item_fingerprint(&["main_merge_note", base_text]);
            let already_recorded =
                find_imported_item(db, source_key, dest_key, "main_merge_note", &fp).is_some();
            let already_in_dest = dest_coord.memory.iter().any(|existing| {
                super::standing_rules::strip_from_attribution(&existing.text)
                    .eq_ignore_ascii_case(base_text)
            });
            if already_recorded || already_in_dest {
                if !already_recorded && !options.dry_run {
                    record_imported_item(
                        db,
                        source_key,
                        dest_key,
                        "main_merge_note",
                        &fp,
                        &dest_ref,
                        hid,
                    )?;
                }
                receipt.already_owned.push(ReceiptEntry {
                    kind: "memoryNote".to_string(),
                    id: format!("memory:{}", idx + 1),
                    title: base_text.chars().take(90).collect(),
                    state: Some("merged".to_string()),
                    reason: "alreadyPresentOnDestination".to_string(),
                    owner: dest_ref.clone(),
                    recoverable: false,
                    target_ref: Some(dest_ref.clone()),
                });
                continue;
            }
            if dest_coord.memory.len() >= super::records::COORDINATOR_MEMORY_MAX_NOTES {
                memory_notes_skipped_cap += 1;
                receipt.skipped.push(ReceiptEntry {
                    kind: "memoryNote".to_string(),
                    id: format!("memory:{}", idx + 1),
                    title: base_text.chars().take(90).collect(),
                    state: Some("skipped".to_string()),
                    reason: "memoryLimitReached".to_string(),
                    owner: source_ref.clone(),
                    recoverable: true,
                    target_ref: None,
                });
                continue;
            }
            let Some(attributed_text) = super::standing_rules::fit_with_attribution(
                &full_note_prefix,
                &short_note_prefix,
                trimmed,
                super::records::COORDINATOR_MEMORY_NOTE_MAX_CHARS,
            ) else {
                memory_notes_skipped_long += 1;
                receipt.skipped.push(ReceiptEntry {
                    kind: "memoryNote".to_string(),
                    id: format!("memory:{}", idx + 1),
                    title: base_text.chars().take(90).collect(),
                    state: Some("skipped".to_string()),
                    reason: "noteTooLongWithAttribution".to_string(),
                    owner: source_ref.clone(),
                    recoverable: true,
                    target_ref: None,
                });
                continue;
            };
            merged_memory_notes_added += 1;
            merged_state_entries += 1;
            let new_id = if options.dry_run {
                format!("M{}", dest_coord.memory.len() + 1)
            } else {
                super::records::allocate_memory_note_id(db, dest_key, &dest_coord.memory)
            };
            dest_coord
                .memory
                .push(super::records::CoordinatorMemoryNote {
                    id: new_id,
                    text: attributed_text,
                    created_at: note.created_at.clone(),
                    until: note.until.clone(),
                    for_release: note.for_release.clone(),
                });
            dest_dirty = true;
            if !options.dry_run {
                record_imported_item(
                    db,
                    source_key,
                    dest_key,
                    "main_merge_note",
                    &fp,
                    &dest_ref,
                    hid,
                )?;
            }
            receipt.moved.push(ReceiptEntry {
                kind: "memoryNote".to_string(),
                id: format!("memory:{}", idx + 1),
                title: base_text.chars().take(90).collect(),
                state: Some("merged".to_string()),
                reason: "mainCoordinatorMerge".to_string(),
                owner: dest_ref.clone(),
                recoverable: true,
                target_ref: Some(dest_ref.clone()),
            });
        }
        if memory_notes_skipped_cap > 0 {
            let msg = format!(
                "{} memory note(s) from \"{source_title}\" stayed behind because the main coordinator reached the {} note limit.",
                memory_notes_skipped_cap,
                super::records::COORDINATOR_MEMORY_MAX_NOTES
            );
            extra_left_behind_lines.push(msg.clone());
            warnings.push(msg);
        }
        if memory_notes_skipped_long > 0 {
            let msg = format!(
                "{} memory note(s) from \"{source_title}\" stayed behind whole (did not fit within the {} char note limit with attribution).",
                memory_notes_skipped_long,
                super::records::COORDINATOR_MEMORY_NOTE_MAX_CHARS
            );
            extra_left_behind_lines.push(msg.clone());
            warnings.push(msg);
        }
        if dest_dirty && !options.dry_run {
            write_coordinator(db, &dest_coord)?;
        }

        // Source's standing rules are merged per rule: checked in `handoff_imported_items` first
        // so deleted rules never come back, never cut if too long, unconfirmed stays unconfirmed.
        let rule_merge = super::standing_rules::merge_standing_rules_per_rule(
            db,
            source_key,
            dest_key,
            &dest_ref,
            &full_note_prefix,
            &short_note_prefix,
            hid,
            options.dry_run,
        )?;
        merged_standing_rules_added = rule_merge.added.len();
        merged_state_entries += rule_merge.added.len();
        for (rule_id, preview) in &rule_merge.added {
            receipt.moved.push(ReceiptEntry {
                kind: "standingRule".to_string(),
                id: rule_id.clone(),
                title: preview.clone(),
                state: Some("merged".to_string()),
                reason: "mainCoordinatorMerge".to_string(),
                owner: dest_ref.clone(),
                recoverable: true,
                target_ref: Some(dest_ref.clone()),
            });
        }
        for (rule_id, preview) in &rule_merge.already_owned {
            receipt.already_owned.push(ReceiptEntry {
                kind: "standingRule".to_string(),
                id: rule_id.clone(),
                title: preview.clone(),
                state: Some("merged".to_string()),
                reason: "alreadyTransferred".to_string(),
                owner: dest_ref.clone(),
                recoverable: false,
                target_ref: Some(dest_ref.clone()),
            });
        }
        for (rule_id, preview) in &rule_merge.skipped_too_long {
            receipt.skipped.push(ReceiptEntry {
                kind: "standingRule".to_string(),
                id: rule_id.clone(),
                title: preview.clone(),
                state: Some("skipped".to_string()),
                reason: "ruleTooLongWithAttribution".to_string(),
                owner: source_ref.clone(),
                recoverable: true,
                target_ref: None,
            });
        }
        if !rule_merge.skipped_too_long.is_empty() {
            let msg = format!(
                "{} standing rule(s) from \"{source_title}\" stayed behind whole (did not fit within the {} char standing rule limit with attribution).",
                rule_merge.skipped_too_long.len(),
                super::standing_rules::MAX_STANDING_RULE_CHARS
            );
            extra_left_behind_lines.push(msg.clone());
            warnings.push(msg);
        }
        for (rule_id, preview) in &rule_merge.skipped_cap {
            receipt.skipped.push(ReceiptEntry {
                kind: "standingRule".to_string(),
                id: rule_id.clone(),
                title: preview.clone(),
                state: Some("skipped".to_string()),
                reason: "standingRulesLimitReached".to_string(),
                owner: source_ref.clone(),
                recoverable: true,
                target_ref: None,
            });
        }
        if !rule_merge.skipped_cap.is_empty() {
            let msg = format!(
                "{} standing rule(s) from \"{source_title}\" stayed behind because the main coordinator reached the {} standing rule limit.",
                rule_merge.skipped_cap.len(),
                super::standing_rules::MAX_STANDING_RULES
            );
            extra_left_behind_lines.push(msg.clone());
            warnings.push(msg);
        }

        (Vec::new(), 0)
    } else {
        classify_coordinator_memories(&source_coord)
    };

    let automations_on_source = crate::automations::list_automations_reporting_to_session(
        db,
        &source_key.0,
        &source_key.1,
    )?;
    let work_numbers_reset = !moved_items.is_empty() && !numbers_preserved;
    let skipped_policy = build_skipped_policy(
        db,
        &SkippedPolicyContext {
            source: &source_coord,
            source_key,
            memory_rules_skipped,
            goal_moved: (carry_v2 && v2_goal_moved) || (merge_main && merged_goal_added),
            instructions_moved: (carry_v2 && v2_instructions_moved)
                || (merge_main && merged_instructions_added),
            standing_rules_moved: carry_v2 || merge_main,
            control_settings_moved: carry_v2 && v2_control_settings_moved,
            item_outcomes_skipped,
            work_numbers_reset,
            finished_work_left_behind,
            automations_on_source: &automations_on_source,
            automations_move_on_commit,
            model_fallback: options.model_fallback.as_ref(),
            approval_not_raised: options.approval_not_raised.as_deref(),
            v2_full_handoff: carry_v2 || merge_main,
            extra_left_behind_lines: &extra_left_behind_lines,
        },
    );
    let v2_state_moved = carry_v2.then(|| {
        json!({
            "goal": v2_goal_moved,
            "instructions": v2_instructions_moved,
            "memoryNotes": v2_memory_notes_moved,
            "standingRules": v2_standing_rules_moved,
            "controlSettings": v2_control_settings_moved,
            "itemOutcomes": item_outcomes_moved,
            "numbersPreserved": numbers_preserved,
        })
    });
    let merged_from_v2 = merge_main.then(|| {
        json!({
            "sourceTitle": source_title,
            "sourceRef": source_ref,
            "goalAdded": merged_goal_added,
            "instructionsAdded": merged_instructions_added,
            "memoryNotesAdded": merged_memory_notes_added,
            "standingRulesAdded": merged_standing_rules_added,
            "itemOutcomesMoved": item_outcomes_moved,
            "keptOwnGoalAndControlSettings": true,
        })
    });

    // 5. Discover pending/unread Live pages and unanswered inline transcript forms on source.
    let source_retired: HashSet<String> =
        crate::visual_pages::read_retired_page_ids(db, &source_key.0, &source_key.1)
            .into_iter()
            .map(|id| id.to_ascii_lowercase())
            .collect();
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

    // Read before the pages leave the old coordinator, which forgets that they were put off.
    let source_put_offs =
        crate::session_chat_open_questions::put_offs(db, &source_key.0, &source_key.1);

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
    let mut pending_page_files: Vec<PendingPageFileMove> = Vec::new();
    for page in &active_pages {
        let summary = crate::visual_pages::published_page_summary(
            root_dir,
            &page.id,
            &source_key.0,
            &source_key.1,
        );
        let untagged_questions = summary.as_ref().is_some_and(|s| s.untagged_questions);
        let raw_tags = summary.map(|s| s.tags).unwrap_or_else(|| {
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
        let kind = if page.awaits_seen || (final_tags.is_empty() && !untagged_questions) {
            "status"
        } else {
            "questions"
        };
        let url = format!("{base_url}/visual/{}", page.id);
        if !options.dry_run {
            pending_page_files.push(PendingPageFileMove {
                page_id: page.id.clone(),
                title: Some(page.title.clone()),
                tag_remap: page_remap,
                kind: MovedPageKind::Published,
            });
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
                        // Its questions carry tags too, moved like the page's own above.
                        let mut remap: HashMap<String, String> = HashMap::new();
                        for tag in crate::visual_pages::stored_page_tags(root_dir, linked_id) {
                            if let Some(number) = TransferTagState::parse_q_number(tag.trim()) {
                                let upper = format!("Q{number}");
                                let assigned = tag_state.assign(&upper);
                                if assigned != upper {
                                    remap.insert(upper, assigned);
                                }
                            }
                        }
                        pending_page_files.push(PendingPageFileMove {
                            page_id: linked_id.clone(),
                            title: None,
                            tag_remap: remap,
                            kind: MovedPageKind::Linked {
                                awaits_seen: lmeta.awaits_seen,
                            },
                        });
                        // Register destination link atomically inside the same SQLite transaction
                        // as source removal (no second DB connection, no post-commit gap).
                        crate::session_chat_open_questions::note_linked_page_on_db(
                            state,
                            db,
                            &dest_key.0,
                            &dest_key.1,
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
            crate::session_chat_open_questions::note_moved_in_page(state, db, dest_key, &page.id);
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

    // The question forms still open in the old chat become Live pages of the new coordinator.
    let forms::Transfer {
        moved: moved_forms,
        pages: form_pages,
        todos: form_todos_to_add,
    } = forms::transfer(
        state,
        forms::Source {
            session: &source_session,
            title: &source_title,
            global_ref: &source_ref,
            base_url: &base_url,
            open: open_forms,
            known: &known_forms,
            removed: &source_removed,
            resources: &source_resources,
        },
        &dest_ref,
        &source_put_offs,
        &mut tag_state,
        options.dry_run,
    )?;
    let form_ids_to_clear: Vec<String> = (moved_forms.iter())
        .filter_map(|row| row["id"].as_str().map(str::to_string))
        .collect();
    for (_, page_id) in form_pages.written() {
        crate::session_chat_open_questions::note_moved_in_page(state, db, dest_key, page_id);
    }
    // What the user put off stays put off, under the id it has now.
    let put_offs: Vec<PutOff> = source_put_offs
        .into_iter()
        .filter_map(|put_off| {
            let form_page = (form_pages.written().iter()).find(|(form, _)| *form == put_off.id);
            let id = match form_page {
                Some((_, page_id)) => page_id.clone(),
                // A page of its own, or one of a thread that moves now.
                None if moved_page_ids.contains(&put_off.id)
                    || moved_threads_page(root_dir, &put_off.id, &moved_threads) =>
                {
                    put_off.id
                }
                None => return None,
            };
            Some(PutOff {
                id,
                until: put_off.until,
            })
        })
        .collect();
    if !options.dry_run {
        crate::session_chat_open_questions::put_off_here(
            state,
            db,
            &dest_key.0,
            &dest_key.1,
            &put_offs,
        )
        .map_err(|error| DomainStateError::corrupt_state(error.to_string()))?;
        let listed = crate::session_chat_open_questions::read_published_page_ids(
            db,
            &dest_key.0,
            &dest_key.1,
        );
        let pages = (moved_pages.iter()).chain(moved_forms.iter());
        for (title, url) in
            pages.filter_map(|row| Some((row["title"].as_str()?, row["url"].as_str()?)))
        {
            if !listed.iter().any(|id| url.ends_with(id.as_str())) {
                warnings.push(format!(
                    "The new coordinator lists no more pages, so \"{title}\" is only at {url}"
                ));
            }
        }
    }

    // 6. Standalone open `sessionNeedsYou` to-dos, open Suggestion cards (-> Later work items),
    //    and non-suggestion unseen status notes (-> dest statuses).
    let mut moved_todos: Vec<Value> = Vec::new();
    let mut moved_statuses: Vec<Value> = Vec::new();
    let mut suggestion_plans: Vec<PlannedLaterItem> = Vec::new();
    let mut needs_you_source_changed: Option<NeedsYouRecord> = None;
    let mut needs_you_dest_changed: Option<NeedsYouRecord> = None;
    {
        let _ = needs_you_lock;
        let fresh_source = repository
            .get_session(&source_key.0, &source_key.1)?
            .unwrap_or_else(|| source_session.clone());
        let fresh_dest = repository
            .get_session(&dest_key.0, &dest_key.1)?
            .unwrap_or_else(|| dest_session.clone());
        let mut src_ny = NeedsYouRecord::of(&fresh_source);
        let mut dst_ny = NeedsYouRecord::of(&fresh_dest);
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
            let old_tag = item.tag.trim().to_ascii_uppercase();
            // Never carry a pending main-import confirmation card to another chat (its button
            // is bound to `source_key`); leave it out and drop its pending entry.
            if !old_tag.is_empty()
                && super::main_import_confirm::is_pending_tag(db, source_key, &old_tag)
            {
                if !options.dry_run {
                    super::main_import_confirm::drop_pending_tag(db, source_key, &old_tag);
                }
                src_dirty = true;
                continue;
            }
            let new_tag = if old_tag.is_empty() {
                tag_state.fresh()
            } else {
                tag_state.assign(&old_tag)
            };
            let remapped_from = (!old_tag.is_empty() && new_tag != old_tag).then_some(old_tag);
            if !dest_todos.iter().any(|known| asks_the_same(known, &item)) {
                item.tag = new_tag.clone();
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

        dst_dirty |= !form_todos_to_add.is_empty();
        dst_ny.open.extend(form_todos_to_add);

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
                if !options.skip_later_conversions {
                    suggestion_plans.extend(expand_suggestion_note(st, &source_title));
                    st.seen_at = now.clone();
                    src_dirty = true;
                }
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
                        if let Some(new_w) = transfer_outcome
                            .num_map
                            .get(&old_w)
                            .or_else(|| options.cancel_item_number_map.get(&old_w))
                        {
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

    // 7. Create Later work items for open Suggestion cards and reminder-type memory notes,
    //    deduplicated against `handoff_imported_items` so retries never duplicate finished or
    //    retitled reminder items.
    let mut next_later_num = if options.dry_run {
        next_item_number(db, dest_key)? + moved_items.len() as i64
    } else {
        next_item_number(db, dest_key)?
    };
    let mut moved_suggestions: Vec<Value> = Vec::new();
    let mut moved_reminders: Vec<Value> = Vec::new();

    for plan in if options.skip_later_conversions {
        Vec::new()
    } else {
        suggestion_plans
            .into_iter()
            .chain(reminder_plans.into_iter())
            .collect()
    } {
        let norm = normalize_title(&plan.title);
        if norm.is_empty() {
            continue;
        }
        let dedupe_kind = if plan.source_kind == "reminder" {
            "memory_note"
        } else {
            "suggestion"
        };
        let fp = handoff_item_fingerprint(&[dedupe_kind, &plan.source_label, &norm]);
        if let Some(existing_ref) = find_imported_item(db, source_key, dest_key, dedupe_kind, &fp) {
            receipt.already_owned.push(ReceiptEntry {
                kind: plan.source_kind.to_string(),
                id: plan.source_label.clone(),
                title: plan.title.clone(),
                state: Some("later".to_string()),
                reason: "alreadyTransferred".to_string(),
                owner: dest_ref.clone(),
                recoverable: false,
                target_ref: Some(existing_ref),
            });
            continue;
        }
        if existing_open_titles.contains(&norm) {
            receipt.already_owned.push(ReceiptEntry {
                kind: plan.source_kind.to_string(),
                id: plan.source_label.clone(),
                title: plan.title.clone(),
                state: Some("later".to_string()),
                reason: "alreadyPresentOnDestination".to_string(),
                owner: dest_ref.clone(),
                recoverable: false,
                target_ref: None,
            });
            continue;
        }
        existing_open_titles.insert(norm);
        let w_ref = if !options.dry_run {
            let mut item = WorkItem {
                number: 0,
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
            let num = insert_new_work_item_in_tx(db, dest_key, &mut item)?;
            let w_ref = format!("W{num}");
            record_imported_item(
                db,
                source_key,
                dest_key,
                dedupe_kind,
                &fp,
                &w_ref,
                options.handoff_id.as_deref(),
            )?;
            w_ref
        } else {
            let num = next_later_num;
            next_later_num += 1;
            format!("W{num}")
        };
        let row = json!({
            "to": w_ref,
            "title": plan.title,
            "detail": plan.detail,
            "from": plan.source_label,
        });
        receipt.moved.push(ReceiptEntry {
            kind: plan.source_kind.to_string(),
            id: plan.source_label,
            title: plan.title,
            state: Some("later".to_string()),
            reason: "importedAsLaterItem".to_string(),
            owner: dest_ref.clone(),
            recoverable: true,
            target_ref: Some(w_ref),
        });
        if plan.source_kind == "suggestion" {
            moved_suggestions.push(row);
        } else {
            moved_reminders.push(row);
        }
    }

    // 7b. Transfer pending scheduled self-reminders, armed delayed sends, queued prompts, pending
    //     passive digests, held `--with-next` notes, and explicitly selected owner-approved notes
    //     when permitted (`options.transfer_pending`). When not permitted, keep pending reminders
    //     and deliveries on the source coordinator and list every skipped item in `receipt.skipped`
    //     so nothing is ever left behind silently (GitHub #2798).
    let (moved_scheduled_reminders, skipped_scheduled_reminders, extra) = if options
        .transfer_pending
    {
        let scheduled = transfer_scheduled_reminders(
            db,
            &dest_session,
            source_key,
            dest_key,
            &dest_ref,
            options,
        )?;
        receipt.moved.extend(scheduled.receipt_entries.moved);
        receipt
            .already_owned
            .extend(scheduled.receipt_entries.already_owned);
        // When `carry_v2` or `merge_main` already copied/merged all memory notes, clear
        // `carry_notes` / `carry_notes_ref` here so `transfer_supplementary_handoff_state` does
        // not append duplicate unattributed copies.
        let extra_opts = if carry_v2 || merge_main {
            let mut stripped = options.clone();
            stripped.carry_notes.clear();
            stripped.carry_notes_ref = false;
            std::borrow::Cow::Owned(stripped)
        } else {
            std::borrow::Cow::Borrowed(options)
        };
        let extra = transfer_supplementary_handoff_state(
            db,
            &source_coord,
            source_key,
            dest_key,
            &source_ref,
            &dest_ref,
            &extra_opts,
        )?;
        (scheduled.moved_rows, Vec::new(), extra)
    } else {
        let skipped = record_skipped_pending_deliveries(db, source_key, &source_ref, &mut receipt)?;
        (Vec::new(), skipped, Default::default())
    };
    if extra.queued_suggestions_moved {
        let record = |key: &SessionKey| {
            let session = repository.get_session(&key.0, &key.1)?;
            Ok::<_, DomainStateError>(session.map(|session| NeedsYouRecord::of(&session)))
        };
        needs_you_source_changed = record(source_key)?.or(needs_you_source_changed);
        needs_you_dest_changed = record(dest_key)?.or(needs_you_dest_changed);
    }
    receipt.moved.extend(extra.receipt_entries.moved);
    receipt
        .already_owned
        .extend(extra.receipt_entries.already_owned);
    receipt.skipped.extend(extra.receipt_entries.skipped);
    receipt.blocked.extend(extra.receipt_entries.blocked);

    // Populate structured receipt rows for moved work items, Live pages, coming pages, to-dos,
    // forms, statuses, shipped-later skips, and skipped policy items so every artifact has an
    // explicit reason and owner.
    for row in &moved_items {
        receipt.moved.push(ReceiptEntry {
            kind: "workItem".to_string(),
            id: row
                .get("from")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            title: row
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            state: row
                .get("status")
                .and_then(Value::as_str)
                .map(str::to_string),
            reason: "transferredWorkItem".to_string(),
            owner: dest_ref.clone(),
            recoverable: true,
            target_ref: row.get("to").and_then(Value::as_str).map(str::to_string),
        });
    }
    for row in &skipped_shipped_later {
        receipt.skipped.push(ReceiptEntry {
            kind: "workItem".to_string(),
            id: row
                .get("from")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            title: row
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            state: Some("finished".to_string()),
            reason: row
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or("alreadyShipped")
                .to_string(),
            owner: dest_ref.clone(),
            recoverable: false,
            target_ref: None,
        });
    }
    for row in &moved_pages {
        let pid = row
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        receipt.moved.push(ReceiptEntry {
            kind: "livePage".to_string(),
            id: pid.clone(),
            title: row
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("Live page")
                .to_string(),
            state: Some("active".to_string()),
            reason: "repointedLivePage".to_string(),
            owner: dest_ref.clone(),
            recoverable: true,
            target_ref: row
                .get("url")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or(Some(pid)),
        });
    }
    for row in &moved_coming_pages {
        receipt.moved.push(ReceiptEntry {
            kind: "comingPage".to_string(),
            id: row
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            title: row
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("Coming page")
                .to_string(),
            state: Some("coming".to_string()),
            reason: "movedComingPage".to_string(),
            owner: dest_ref.clone(),
            recoverable: true,
            target_ref: Some(dest_ref.clone()),
        });
    }
    for row in &moved_todos {
        receipt.moved.push(ReceiptEntry {
            kind: "todo".to_string(),
            id: row
                .get("tag")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            title: row
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            state: Some("open".to_string()),
            reason: "movedOpenAsk".to_string(),
            owner: dest_ref.clone(),
            recoverable: true,
            target_ref: row.get("tag").and_then(Value::as_str).map(str::to_string),
        });
    }
    for row in &moved_forms {
        receipt.moved.push(ReceiptEntry {
            kind: "form".to_string(),
            id: row
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            title: row
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            state: Some("open".to_string()),
            reason: "movedInlineForm".to_string(),
            owner: dest_ref.clone(),
            recoverable: true,
            target_ref: Some(dest_ref.clone()),
        });
    }
    for row in &moved_statuses {
        receipt.moved.push(ReceiptEntry {
            kind: "status".to_string(),
            id: row
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            title: row
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            state: Some("unseen".to_string()),
            reason: "movedUnseenStatus".to_string(),
            owner: dest_ref.clone(),
            recoverable: true,
            target_ref: row.get("id").and_then(Value::as_str).map(str::to_string),
        });
    }
    if let Some(policy_obj) = skipped_policy.as_object() {
        for (policy_key, policy_val) in policy_obj {
            match policy_key.as_str() {
                "lines" | "automationsMovingOnCommit" => continue,
                "automationsLeftBehind" => {
                    if let Some(arr) = policy_val.as_array() {
                        for auto in arr {
                            let id = auto["id"].as_str().unwrap_or_default().to_string();
                            let name = auto["name"].as_str().unwrap_or(&id).to_string();
                            receipt.skipped.push(ReceiptEntry {
                                kind: "automation".to_string(),
                                id,
                                title: format!(
                                    "Automation \"{name}\" still reports to {source_title}"
                                ),
                                state: Some("leftOnSource".to_string()),
                                reason: "automationReportsToOldSession".to_string(),
                                owner: source_ref.clone(),
                                recoverable: false,
                                target_ref: None,
                            });
                        }
                    }
                    continue;
                }
                "modelFallback" => {
                    if let Some(desc) = options.model_fallback.as_ref().and_then(|fb| fb.describe())
                    {
                        receipt.skipped.push(ReceiptEntry {
                            kind: "modelFallback".to_string(),
                            id: "modelFallback".to_string(),
                            title: desc,
                            state: Some("fallback".to_string()),
                            reason: "successorModelFallback".to_string(),
                            owner: dest_ref.clone(),
                            recoverable: false,
                            target_ref: Some(dest_ref.clone()),
                        });
                    }
                    continue;
                }
                "approvalNotRaised" => {
                    if let Some(notice) = policy_val.as_str() {
                        receipt.skipped.push(ReceiptEntry {
                            kind: "approvalLevel".to_string(),
                            id: "approvalNotRaised".to_string(),
                            title: notice.to_string(),
                            state: Some("keptStricter".to_string()),
                            reason: "approvalNeverRaised".to_string(),
                            owner: dest_ref.clone(),
                            recoverable: false,
                            target_ref: Some(dest_ref.clone()),
                        });
                    }
                    continue;
                }
                _ => {}
            }
            let skipped_any =
                policy_val.as_bool() == Some(true) || policy_val.as_u64().is_some_and(|n| n > 0);
            if skipped_any {
                let (kind, reason) = match policy_key.as_str() {
                    "standingRulesSkipped" => ("standingRule", "standingRulesNotCopied"),
                    "controlSettingsSkipped" => ("controlSettings", "controlSettingsNotCopied"),
                    "itemOutcomesSkipped" => ("itemOutcome", "itemOutcomesNotCopied"),
                    "workNumbersReset" => ("workNumbers", "workNumbersResetToW1"),
                    "finishedWorkLeftBehind" => ("finishedWork", "finishedWorkStaysInOldChat"),
                    _ => ("policy", "standingInstructionsNeverCopied"),
                };
                receipt.skipped.push(ReceiptEntry {
                    kind: kind.to_string(),
                    id: policy_key.clone(),
                    title: format!("{policy_key}: {policy_val}"),
                    state: Some("notCopied".to_string()),
                    reason: reason.to_string(),
                    owner: source_ref.clone(),
                    recoverable: false,
                    target_ref: None,
                });
            }
        }
    }

    // Clear moved inline form ids & withdraw moved resource entries on source.
    // All presentation broadcasts, secondary-connection refreshes, panel rebuilds, and summary
    // page publishing are deferred to `ImportPostCommit` so they run strictly after commit with
    // no lock inversion or pre-save announcements.
    let mut id_lists_changed = false;
    if !options.dry_run {
        id_lists_changed = !moved_page_ids.is_empty() || !form_ids_to_clear.is_empty();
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
        crate::session_chat_resources::mark_entries_withdrawn(
            db,
            &source_key.0,
            &source_key.1,
            &withdraw_ids,
        );
        if let Some(events) = events.as_deref_mut() {
            crate::server::queue_session_change(events, repository, &source_key.0, &source_key.1)?;
            crate::server::queue_session_change(events, repository, &dest_key.0, &dest_key.1)?;
        }
    }

    let total_moved = receipt
        .moved
        .iter()
        .filter(|r| r.kind == "userRequest")
        .count()
        + moved_items.len()
        + moved_threads.len()
        + moved_todos.len()
        + moved_forms.len()
        + moved_pages.len()
        + moved_coming_pages.len()
        + moved_suggestions.len()
        + moved_reminders.len()
        + moved_statuses.len()
        + moved_scheduled_reminders.len()
        + extra.delayed_sends_moved
        + extra.queued_prompts_moved
        + extra.digest_lines_moved
        + extra.unlinked_pages_moved
        + extra.held_with_next_moved
        + extra.selected_notes_moved
        + v2_state_moved_entries
        + merged_state_entries;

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
        "scheduledReminders": moved_scheduled_reminders.len(),
        "skippedScheduledReminders": skipped_scheduled_reminders.len(),
        "delayedSends": extra.delayed_sends_moved,
        "queuedPrompts": extra.queued_prompts_moved,
        "digestLines": extra.digest_lines_moved,
        "unlinkedPageReminders": extra.unlinked_pages_moved,
        "heldWithNext": extra.held_with_next_moved,
        "selectedNotes": extra.selected_notes_moved,
        "requestsCopied": transfer_outcome.request_map.len(),
        "unlinkedRequestsSkipped": skipped_unlinked_requests,
        "skippedShippedLater": skipped_shipped_later.len(),
        "skippedSleepingThreads": skipped_sleeping_threads.len(),
        "leftResolvedOrClosedThreads": left_resolved_or_closed_count,
        "alreadyOwned": receipt.already_owned.len(),
        "blocked": receipt.blocked.len(),
        "totalMoved": total_moved,
    });

    // 8. Reserve and (post-commit) publish a single v2 summary Live page on destination unless
    //    dry-run / --no-page, deduplicating concurrent calls and crash/failure retries via
    //    `handoff_imported_items` (`pending:<uuid>`) plus durable summary payload in `metadata`
    //    (`pendingImportSummary:<fp>`) so retries never render a blank page or publish duplicates.
    let mut summary_page: Option<Value> = None;
    let mut pending_summary_page: Option<PendingSummaryPage> = None;
    let summary_fp = handoff_item_fingerprint(&["summary_page", &source_ref, &dest_ref]);
    if !options.dry_run && !options.no_page {
        let existing = find_imported_item(db, source_key, dest_key, "summary_page", &summary_fp);
        match existing {
            Some(ref existing_page_id)
                if !existing_page_id.starts_with(SUMMARY_PAGE_PENDING_PREFIX) =>
            {
                if total_moved > 0 {
                    let url = format!("{base_url}/visual/{existing_page_id}");
                    summary_page = Some(json!({
                        "id": existing_page_id,
                        "title": format!("Imported open work from {source_title}"),
                        "url": url,
                        "reused": true,
                    }));
                }
            }
            existing_pending => {
                let already_in_flight = existing_pending.as_ref().is_some_and(|pending| {
                    in_flight_summary_pages()
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .contains(pending)
                });
                if !already_in_flight {
                    if let Some(published_id) =
                        find_existing_published_summary_page(root_dir, db, dest_key, &summary_fp)
                    {
                        record_imported_item(
                            db,
                            source_key,
                            dest_key,
                            "summary_page",
                            &summary_fp,
                            &published_id,
                            options.handoff_id.as_deref(),
                        )?;
                        clear_pending_summary_payload(db, &summary_fp);
                        let url = format!("{base_url}/visual/{published_id}");
                        summary_page = Some(json!({
                            "id": published_id,
                            "title": format!("Imported open work from {source_title}"),
                            "url": url,
                            "reused": true,
                        }));
                    } else if total_moved > 0 {
                        let page_title = format!("Imported open work from {source_title}");
                        let mut raw_html = render_import_summary_html(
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
                            &moved_scheduled_reminders,
                            &skipped_scheduled_reminders,
                            &moved_statuses,
                            &skipped_sleeping_threads,
                            left_resolved_or_closed_count,
                            &skipped_policy,
                            v2_state_moved.as_ref(),
                            merged_from_v2.as_ref(),
                            &warnings,
                        );
                        raw_html.push('\n');
                        raw_html.push_str(&summary_page_marker(&summary_fp));
                        let reservation =
                            format!("{SUMMARY_PAGE_PENDING_PREFIX}{}", uuid::Uuid::new_v4());
                        record_imported_item(
                            db,
                            source_key,
                            dest_key,
                            "summary_page",
                            &summary_fp,
                            &reservation,
                            options.handoff_id.as_deref(),
                        )?;
                        write_pending_summary_payload(db, &summary_fp, &page_title, &raw_html)?;
                        pending_summary_page = Some(PendingSummaryPage {
                            page_title,
                            raw_html,
                            summary_fp,
                            reservation,
                            base_url: base_url.clone(),
                        });
                    } else if existing_pending.is_some() {
                        if let Some(saved) = read_pending_summary_payload(db, &summary_fp) {
                            let reservation =
                                format!("{SUMMARY_PAGE_PENDING_PREFIX}{}", uuid::Uuid::new_v4());
                            record_imported_item(
                                db,
                                source_key,
                                dest_key,
                                "summary_page",
                                &summary_fp,
                                &reservation,
                                options.handoff_id.as_deref(),
                            )?;
                            pending_summary_page = Some(PendingSummaryPage {
                                page_title: saved.title,
                                raw_html: saved.html,
                                summary_fp,
                                reservation,
                                base_url: base_url.clone(),
                            });
                        }
                    }
                }
            }
        }
    }

    // 9. Prepare short handover note for the old coordinator (sent after dropping `db`).
    //    Uses a deterministic `send_request_id` so retries never double-send the note.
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
        if !moved_scheduled_reminders.is_empty() {
            parts.push(plural(
                moved_scheduled_reminders.len(),
                "scheduled reminder",
            ));
        }
        if extra.queued_prompts_moved > 0 {
            parts.push(plural(extra.queued_prompts_moved, "queued message"));
        }
        if extra.selected_notes_moved > 0 {
            parts.push(plural(extra.selected_notes_moved, "selected note"));
        }
        let summary_bits = parts.join(", ");
        let tail = if skipped_sleeping_threads.is_empty() {
            "Nothing open remains here; this coordinator can be closed safely."
        } else {
            "No active work remains here (only unattached sleeping threads were left behind)."
        };
        let policy_tail = if carry_v2 {
            "Finished work stays here as history."
        } else if merge_main {
            "Your goal, instructions, memory notes, and standing rules were added to the main coordinator with attribution; Control panel settings and finished work stay here."
        } else {
            "Standing instructions, memory rules and playbook overrides were not copied."
        };
        let note_text = format!(
            "Ghostex coordinator handover: your open work ({summary_bits}) moved to \"{dest_title}\" ({dest_ref}). {tail} {policy_tail} No action needed."
        );
        let source_running = effective_lifecycle_state(&source_session) == "running";
        let stable_note_key = options.handoff_id.as_deref().unwrap_or("direct");
        Some(OldCoordinatorNote {
            source_key: source_key.clone(),
            source_running,
            text: note_text,
            send_request_id: format!(
                "coordinator-import-{}-{}-{}",
                source_key.1, dest_key.1, stable_note_key
            ),
        })
    } else {
        None
    };

    let item_number_map: Map<String, Value> = transfer_outcome
        .num_map
        .iter()
        .map(|(old_n, new_n)| (old_n.to_string(), json!(new_n)))
        .collect();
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
        "receipt": receipt.to_json(),
        "workItems": moved_items,
        "threads": moved_threads,
        "approvals": moved_approvals,
        "todos": moved_todos,
        "forms": moved_forms,
        "pages": moved_pages,
        "comingPages": moved_coming_pages,
        "suggestions": moved_suggestions,
        "reminders": moved_reminders,
        "scheduledReminders": moved_scheduled_reminders,
        "skippedScheduledReminders": skipped_scheduled_reminders,
        "statuses": moved_statuses,
        "skippedSleepingThreads": skipped_sleeping_threads,
        "skippedAlreadyShippedLater": skipped_shipped_later,
        "skippedPolicy": skipped_policy,
        "v2StateMoved": v2_state_moved,
        "mergedFromV2": merged_from_v2,
        "itemNumberMap": Value::Object(item_number_map),
        "tagRemaps": tag_state.remap,
        "summaryPage": summary_page,
        "warnings": warnings,
        "oldCoordinatorNotified": if options.dry_run || options.no_note || total_moved == 0 {
            "skipped"
        } else {
            "pending"
        },
    });
    let post_commit = if options.dry_run {
        ImportPostCommit::default()
    } else {
        ImportPostCommit {
            active: true,
            source_key: source_key.clone(),
            dest_key: dest_key.clone(),
            source_ref: source_ref.clone(),
            dest_ref: dest_ref.clone(),
            handoff_id: options.handoff_id.clone(),
            needs_you_source_changed,
            needs_you_dest_changed,
            page_file_moves: pending_page_files,
            form_pages,
            put_offs,
            id_lists_changed,
            repoint_secret_requests: extra.repoint_secret_requests,
            repoint_compensated: false,
            summary_page: pending_summary_page,
            summary_in_flight_guard: None,
        }
    };
    Ok((result, old_note, moved_remote_threads, post_commit))
}

/// Delivers the post-import handover note to the source coordinator without failing the import if
/// the old coordinator is sleeping, stopped, or headless (falls back to passive digest).
pub(crate) async fn deliver_old_coordinator_note(
    state: &Arc<AppState>,
    note: OldCoordinatorNote,
) -> &'static str {
    if note.source_running {
        let sent = crate::server::send_handover_notice_to_running_source(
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

// CDXC:Coordinators 2026-12-13 FIX: linking a new thread intentionally clears
// pending sends and prompt receipts. A handoff changes only the existing owner.
fn transfer_thread_owner(
    db: &Connection,
    source: &SessionKey,
    dest: &SessionKey,
    thread: &SessionKey,
    server: Option<&str>,
) -> Result<(), DomainStateError> {
    let table = if server.is_some() {
        "coordinator_remote_threads"
    } else {
        "coordinator_threads"
    };
    let server_clause = if server.is_some() {
        "AND serverId=?8"
    } else {
        "AND ?8 IS NULL"
    };
    let changed=db.execute(&format!("UPDATE {table} SET coordinatorProjectId=?1, coordinatorSessionId=?2, updatedAt=?3 WHERE projectId=?4 AND sessionId=?5 AND coordinatorProjectId=?6 AND coordinatorSessionId=?7 {server_clause}"),
      params![dest.0,dest.1,now_iso(),thread.0,thread.1,source.0,source.1,server]).map_err(sql_error)?;
    if changed != 1 {
        return Err(DomainStateError::bad_request(
            "The thread's owner changed. Refresh the handoff.",
        ));
    }
    if server.is_some() {
        if db.is_autocommit() {
            super::remote_threads::note_remote_threads_written();
        }
    } else {
        if db.is_autocommit() {
            super::records::note_coordinator_threads_written();
        }
        // Invalidate even an unactivated reservation. A remote thread can
        // share the same project and session IDs with a local one.
        crate::coordinators::task_wait::cancel(&thread.0, &thread.1);
    }
    Ok(())
}

#[path = "import/forms.rs"]
mod forms;
#[path = "import/helpers.rs"]
mod helpers;
pub use helpers::is_reminder_memory_note;
use helpers::*;
#[path = "import/threads.rs"]
mod threads;
