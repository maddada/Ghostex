//! Active coordinator pipeline tracking: outcome metadata (`requestedAt` -> `verifiedAt`),
//! requested-target priority, scope-version invalidation, zero-owner pipeline wake sweep,
//! due `--until` wakeups, and remote idle-cue classification.
//!
//! CDXC:Coordinators 2026-12-13 DECISION (W181, Q1118-Q1119):
//! User: "we need the coordinator to be active and help the user and not delay like this".
//! Picked all five Wave 1 universal fixes on "Active coordinators that follow work through":
//! 1. `non-code-finished`: completed non-code tasks always post unread in Finished unless covered
//!    by an open Live page or explicit `--no-status`.
//! 2. `unowned-pipeline-wake`: lightweight ~2m zero-owner sweep + missing wake triggers
//!    (`parent_ready_to_close`, `item delivered`, due `--until`, remote completions, plain
//!    `## Blocked` headings, exact unblocked `W<n>` IDs).
//! 3. `outcome-target-priority`: one Outcome Item tracked from `requestedAt` to `verifiedAt` with
//!    requested-target-first scheduling.
//! 4. `scope-version-guard`: `scopeVersion` bumps push updated criteria immediately to active
//!    workers and flag/retire superseded review pages/asks before they sit in Inbox.
//! 5. `remote-recovery-parity`: remote `IdleWatch`, auto-item attach, `note --wake`, restart
//!    recovery, retry tracking, SQLite compaction queue persistence, and silent-completion safety.
//!
//! Zero SQLite schema migrations: all outcome and wake-dedup state lives in additive `metadata`
//! keys, keeping older `gxserver` builds and `v11.2.1+` phones 100% compatible.

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::playbook::{read_metadata, write_metadata};
use super::records::{now_iso, sql_error, SessionKey};
use super::work::WorkItem;
use crate::domain::DomainStateError;

const OUTCOME_KEY_PREFIX: &str = "coordinatorItemOutcome/v1";
const UNOWNED_WAKE_KEY: &str = "coordinators.unownedWake.v1";
const DUE_DATE_WAKE_KEY: &str = "coordinators.dueDateWake.v1";
const MAX_MILESTONES_PER_ITEM: usize = 32;
const MAX_SCOPE_NOTE_CHARS: usize = 1_200;
const MAX_TARGET_CHARS: usize = 120;
const MAX_DONE_WHEN_CHARS: usize = 240;

/// Default unowned-pipeline grace period (2 minutes) before waking a v2 coordinator to assign the
/// next owner for an open Outcome Item that has zero active threads, open asks, or open waits.
pub const DEFAULT_UNOWNED_PIPELINE_WAKE_MS: i64 = 120_000;

/// Minimum cooldown (30 minutes) before waking the same coordinator again about the same item
/// (CDXC:Coordinators 2026-12-23 Q1132 `dedupe-plus-backoff`), scaled by
/// `GXSERVER_TEST_STALL_SCALE` in test servers.
pub const DEFAULT_UNOWNED_PIPELINE_COOLDOWN_MS: i64 = 30 * 60 * 1_000;

/// Effective unowned-pipeline wake delay (respects `GXSERVER_TEST_STALL_SCALE` in test servers).
pub fn unowned_pipeline_wake_ms() -> i64 {
    let scale = std::env::var("GXSERVER_TEST_STALL_SCALE")
        .ok()
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|v| *v > 0.0 && *v <= 1.0)
        .unwrap_or(1.0);
    ((DEFAULT_UNOWNED_PIPELINE_WAKE_MS as f64) * scale)
        .round()
        .max(1_000.0) as i64
}

/// Effective per-item cooldown between unowned-pipeline wakes (30m in production).
pub fn unowned_pipeline_cooldown_ms() -> i64 {
    let scale = std::env::var("GXSERVER_TEST_STALL_SCALE")
        .ok()
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|v| *v > 0.0 && *v <= 1.0)
        .unwrap_or(1.0);
    ((DEFAULT_UNOWNED_PIPELINE_COOLDOWN_MS as f64) * scale)
        .round()
        .max(2_000.0) as i64
}

/// One recorded lifecycle milestone on an Outcome Item.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct OutcomeMilestone {
    pub kind: String,
    pub at: String,
    pub detail: String,
}

/// Additive outcome and scope-version metadata stored per `W<n>` work item.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct ItemOutcomeMeta {
    /// First confirmed expiry when the shared metadata timestamp was too recent to prune.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expired_since: Option<String>,
    pub requested_at: String,
    pub target: String,
    pub done_when: String,
    pub scope_version: u32,
    pub scope_note: String,
    pub scope_updated_at: String,
    pub verified_at: String,
    pub milestones: Vec<OutcomeMilestone>,
    /// Last `scope_version` pushed to each thread session key (`pid:sid` or `srv:pid:sid`).
    pub thread_scope_versions: BTreeMap<String, u32>,
}

impl ItemOutcomeMeta {
    pub fn effective_scope_version(&self) -> u32 {
        self.scope_version.max(1)
    }

    pub fn has_non_main_target(&self) -> bool {
        let t = self.target.trim();
        !t.is_empty() && !t.eq_ignore_ascii_case("main")
    }

    pub fn target_unmet_after_landed(&self, landed: &str) -> bool {
        landed.trim().eq_ignore_ascii_case("main")
            && self.has_non_main_target()
            && self.verified_at.trim().is_empty()
    }
}

fn outcome_storage_key(coord: &SessionKey) -> String {
    format!("{OUTCOME_KEY_PREFIX}/{}/{}", coord.0, coord.1)
}

fn clamp_chars(s: &str, max: usize) -> String {
    s.trim().chars().take(max).collect()
}

fn parse_iso_ms(raw: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(raw.trim())
        .ok()
        .map(|dt| dt.timestamp_millis())
}

/// Reads all per-item outcome metadata for `coord`, keyed by item number (`"12"` -> meta).
pub fn read_item_outcomes(db: &Connection, coord: &SessionKey) -> HashMap<i64, ItemOutcomeMeta> {
    let Ok(val) = read_metadata(db, &outcome_storage_key(coord)) else {
        return HashMap::new();
    };
    let Some(obj) = val.as_object() else {
        return HashMap::new();
    };
    let mut out = HashMap::new();
    for (k, v) in obj {
        if let (Ok(num), Ok(meta)) = (k.parse::<i64>(), serde_json::from_value(v.clone())) {
            out.insert(num, meta);
        }
    }
    out
}

fn write_item_outcomes(db: &Connection, coord: &SessionKey, map: &HashMap<i64, ItemOutcomeMeta>) {
    if map.is_empty() {
        let _ = db.execute(
            "DELETE FROM metadata WHERE key = ?1",
            [outcome_storage_key(coord)],
        );
        return;
    }
    let mut obj = Map::new();
    for (num, meta) in map {
        obj.insert(num.to_string(), json!(meta));
    }
    let _ = write_metadata(db, &outcome_storage_key(coord), &Value::Object(obj));
}

/// Reserve numbers whose notes outlived the item, including unpinned threads. A new item must
/// never inherit their target, scope or original request time.
pub(super) fn outcome_numbers(
    db: &Connection,
    coord: &SessionKey,
) -> Result<HashSet<i64>, DomainStateError> {
    let mut stmt = db
        .prepare_cached("SELECT note.key FROM metadata m, json_each(m.value) note WHERE m.key = ?1")
        .map_err(sql_error)?;
    let keys = stmt
        .query_map([outcome_storage_key(coord)], |row| row.get::<_, String>(0))
        .map_err(sql_error)?;
    let mut numbers = HashSet::new();
    for key in keys {
        if let Ok(number) = key.map_err(sql_error)?.parse::<i64>() {
            numbers.insert(number);
        }
    }
    Ok(numbers)
}

/// Runs under the work-item prune savepoint, after the DELETE has obtained the write lock.
///
/// CDXC:Coordinators 2027-01-01 DECISION:
/// The user chose to clean up only confirmed old notes. A missing row proves neither age nor expiry: unpinning, cancelling a handoff and restoring a session can all separate notes from items. Ordinary chats own notes too, even without a coordinator record.
pub(super) fn prune_item_outcomes(
    db: &Connection,
    coord: &SessionKey,
    removed: &[WorkItem],
    cutoff: DateTime<Utc>,
) -> Result<(), DomainStateError> {
    debug_assert!(!db.is_autocommit());
    let key = outcome_storage_key(coord);
    let Some((raw, updated)) = db
        .query_row(
            "SELECT value, updatedAt FROM metadata WHERE key = ?1",
            [&key],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()
        .map_err(sql_error)?
    else {
        return Ok(());
    };
    let Ok(Value::Object(mut notes)) = serde_json::from_str(&raw) else {
        return Ok(());
    };
    let old = |at: &str| DateTime::parse_from_rfc3339(at).is_ok_and(|t| t < cutoff);
    let mut expired = HashSet::new();
    for item in removed {
        if (item.status == "finished" || item.dropped_at.is_some())
            && item.finished_at.as_deref().is_none_or(old)
            && item.dropped_at.as_deref().is_none_or(old)
            && !item
                .history
                .iter()
                .any(|event| event.kind == "transfer" && event.status == "dropped")
        {
            expired.insert(item.number);
        }
    }
    // Only inspect archive rows that still have a note. An active row always wins, even if
    // an old copy is also archived. Read errors abort before any metadata is written.
    let mut stmt = db
        .prepare_cached(
            "SELECT n.key, w.itemNumber, a.finishedAt FROM json_each(?1) n
         LEFT JOIN coordinator_work_items w ON w.coordinatorProjectId = ?2
           AND w.coordinatorSessionId = ?3 AND w.itemNumber = n.key
         LEFT JOIN coordinator_work_archive a ON a.coordinatorProjectId = ?2
           AND a.coordinatorSessionId = ?3 AND a.itemNumber = n.key",
        )
        .map_err(sql_error)?;
    let mut rows = stmt
        .query(params![raw, coord.0, coord.1])
        .map_err(sql_error)?;
    let mut changed = false;
    let now = now_iso();
    while let Some(row) = rows.next().map_err(sql_error)? {
        let name: String = row.get(0).map_err(sql_error)?;
        let Ok(number) = name.parse::<i64>() else {
            continue;
        };
        if number <= 0 || number.to_string() != name {
            continue;
        }
        let Some(note) = notes.get_mut(&name).and_then(Value::as_object_mut) else {
            continue;
        };
        let active: Option<i64> = row.get(1).map_err(sql_error)?;
        let archived: Option<String> = row.get(2).map_err(sql_error)?;
        if active.is_some() {
            changed |= note.remove("expiredSince").is_some();
            continue;
        }
        let since = note.get("expiredSince");
        if archived.as_deref().is_some_and(|at| !old(at))
            || (since.is_none() && !expired.contains(&number) && archived.is_none())
        {
            continue;
        }
        // A target or "done when" can be edited after completion and has no timestamp of its
        // own. The shared row's last write is an upper bound. Give uncertain entries a full
        // week from observation so other items' edits cannot postpone cleanup indefinitely.
        if since.map_or_else(|| old(&updated), |at| at.as_str().is_some_and(old)) {
            let Ok(outcome) =
                serde_json::from_value::<ItemOutcomeMeta>(Value::Object(note.clone()))
            else {
                continue;
            };
            if [
                &outcome.requested_at,
                &outcome.scope_updated_at,
                &outcome.verified_at,
            ]
            .into_iter()
            .chain(outcome.milestones.iter().map(|m| &m.at))
            .any(|at| !at.is_empty() && !old(at))
            {
                continue;
            }
            notes.remove(&name);
            changed = true;
        } else if since.is_none() {
            note.insert("expiredSince".to_string(), json!(now));
            changed = true;
        }
    }
    if changed {
        if notes.is_empty() {
            db.execute("DELETE FROM metadata WHERE key = ?1", [&key])
                .map_err(sql_error)?;
        } else {
            write_metadata(db, &key, &Value::Object(notes))?;
        }
    }
    Ok(())
}

/// Reads one item's outcome metadata if present.
pub fn read_item_outcome(db: &Connection, coord: &SessionKey, number: i64) -> ItemOutcomeMeta {
    read_item_outcomes(db, coord)
        .remove(&number)
        .unwrap_or_default()
}

/// Copies per-item outcome metadata (`requestedAt`, `target`, `doneWhen`) for moved work items
/// using `num_map` (`old_num -> new_num`) while keeping `from` intact until commit.
/// Returns `(copied_count, skipped_with_targets_count)`.
pub fn copy_item_outcomes_for_handoff(
    db: &Connection,
    from: &SessionKey,
    to: &SessionKey,
    num_map: &HashMap<i64, i64>,
    carry: bool,
    dry_run: bool,
) -> (usize, usize) {
    let source = read_item_outcomes(db, from);
    if source.is_empty() || num_map.is_empty() {
        return (0, 0);
    }
    let has_content = |m: &ItemOutcomeMeta| {
        !m.target.trim().is_empty()
            || !m.done_when.trim().is_empty()
            || !m.requested_at.trim().is_empty()
    };
    if !carry {
        let skipped = num_map
            .keys()
            .filter(|old| source.get(old).is_some_and(has_content))
            .count();
        return (0, skipped);
    }
    let mut dest = read_item_outcomes(db, to);
    let mut copied = 0usize;
    for (&old_num, &new_num) in num_map {
        let Some(meta) = source.get(&old_num) else {
            continue;
        };
        if !has_content(meta) {
            continue;
        }
        let mut copied_meta = meta.clone();
        copied_meta.expired_since = None;
        dest.insert(new_num, copied_meta);
        copied += 1;
    }
    if copied > 0 && !dry_run && from != to {
        write_item_outcomes(db, to, &dest);
    }
    (copied, 0)
}

/// Moves a coordinator's outcome metadata to `to`, replacing any stale row at `to` and removing
/// `from`'s row so moving a coordinator back to an earlier key never resurrects old outcomes.
pub fn carry_item_outcomes(
    db: &Connection,
    from: &SessionKey,
    to: &SessionKey,
) -> Result<(), DomainStateError> {
    if from == to {
        return Ok(());
    }
    let from_key = outcome_storage_key(from);
    let to_key = outcome_storage_key(to);
    db.execute("DELETE FROM metadata WHERE key = ?1", [&to_key])
        .map_err(sql_error)?;
    db.execute(
        "INSERT INTO metadata (key, value, updatedAt) \
         SELECT ?2, value, ?3 FROM metadata WHERE key = ?1",
        params![&from_key, &to_key, now_iso()],
    )
    .map_err(sql_error)?;
    db.execute("DELETE FROM metadata WHERE key = ?1", [&from_key])
        .map_err(sql_error)?;
    Ok(())
}

/// Initializes or updates outcome metadata (`requestedAt`, `target`, `doneWhen`) on a work item.
pub fn upsert_item_outcome(
    db: &Connection,
    coord: &SessionKey,
    number: i64,
    requested_at: Option<&str>,
    target: Option<&str>,
    done_when: Option<&str>,
) -> ItemOutcomeMeta {
    let mut map = read_item_outcomes(db, coord);
    let entry = map.entry(number).or_default();
    entry.expired_since = None;
    if entry.scope_version == 0 {
        entry.scope_version = 1;
    }
    if let Some(req) = requested_at.map(str::trim).filter(|s| !s.is_empty()) {
        // Keep the earliest recorded request timestamp so user wait never resets mid-flight.
        let keep_earlier = parse_iso_ms(&entry.requested_at)
            .zip(parse_iso_ms(req))
            .is_none_or(|(old_ms, new_ms)| new_ms < old_ms);
        if entry.requested_at.is_empty() || keep_earlier {
            entry.requested_at = req.to_string();
        }
    }
    if let Some(t) = target {
        entry.target = clamp_chars(t, MAX_TARGET_CHARS);
    }
    if let Some(dw) = done_when {
        entry.done_when = clamp_chars(dw, MAX_DONE_WHEN_CHARS);
    }
    let result = entry.clone();
    write_item_outcomes(db, coord, &map);
    result
}

/// Appends one chronological milestone to `number` (capped at `MAX_MILESTONES_PER_ITEM`).
pub fn record_item_milestone(
    db: &Connection,
    coord: &SessionKey,
    number: i64,
    kind: &str,
    detail: &str,
) {
    let mut map = read_item_outcomes(db, coord);
    let entry = map.entry(number).or_default();
    entry.expired_since = None;
    if entry.scope_version == 0 {
        entry.scope_version = 1;
    }
    let at = now_iso();
    if kind == "verified" {
        entry.verified_at = at.clone();
    }
    entry.milestones.push(OutcomeMilestone {
        kind: kind.trim().to_string(),
        at,
        detail: clamp_chars(detail, 240),
    });
    if entry.milestones.len() > MAX_MILESTONES_PER_ITEM {
        let drop_n = entry.milestones.len() - MAX_MILESTONES_PER_ITEM;
        entry.milestones.drain(..drop_n);
    }
    write_item_outcomes(db, coord, &map);
}

/// Bumps `scopeVersion` on `number`, stores the updated criteria, records a `scope-changed`
/// milestone, and returns `(new_version, scope_updated_at, clean_criteria)`.
pub fn bump_item_scope(
    db: &Connection,
    coord: &SessionKey,
    number: i64,
    criteria: &str,
) -> (u32, String, String) {
    let mut map = read_item_outcomes(db, coord);
    let entry = map.entry(number).or_default();
    entry.expired_since = None;
    let next_ver = entry.effective_scope_version().saturating_add(1);
    let at = now_iso();
    let clean = clamp_chars(criteria, MAX_SCOPE_NOTE_CHARS);
    entry.scope_version = next_ver;
    entry.scope_note = clean.clone();
    entry.scope_updated_at = at.clone();
    entry.milestones.push(OutcomeMilestone {
        kind: "scope-changed".to_string(),
        at: at.clone(),
        detail: clamp_chars(&format!("v{next_ver}: {clean}"), 240),
    });
    if entry.milestones.len() > MAX_MILESTONES_PER_ITEM {
        let drop_n = entry.milestones.len() - MAX_MILESTONES_PER_ITEM;
        entry.milestones.drain(..drop_n);
    }
    write_item_outcomes(db, coord, &map);
    (next_ver, at, clean)
}

/// Records that `thread_key` has been synced with `version` of `number`'s scope.
pub fn mark_thread_scope_synced(
    db: &Connection,
    coord: &SessionKey,
    number: i64,
    thread_key: &str,
    version: u32,
) {
    if thread_key.trim().is_empty() {
        return;
    }
    let mut map = read_item_outcomes(db, coord);
    let entry = map.entry(number).or_default();
    entry.expired_since = None;
    entry
        .thread_scope_versions
        .insert(thread_key.trim().to_string(), version.max(1));
    write_item_outcomes(db, coord, &map);
}

/// Returns `Some((latest_version, scope_note))` when `thread_key` is behind the item's latest
/// bumped `scopeVersion` (i.e. a scope update has not yet been acknowledged by that thread).
pub fn stale_scope_for_thread(
    db: &Connection,
    coord: &SessionKey,
    number: i64,
    thread_key: &str,
) -> Option<(u32, String)> {
    let meta = read_item_outcome(db, coord, number);
    let latest = meta.effective_scope_version();
    if latest <= 1 || meta.scope_note.trim().is_empty() {
        return None;
    }
    let seen = meta
        .thread_scope_versions
        .get(thread_key.trim())
        .copied()
        .unwrap_or(1);
    (seen < latest).then(|| (latest, meta.scope_note))
}

/// Enriches a serialized work item JSON object with additive outcome/target/scope fields.
pub fn enrich_item_json(
    item_json: &mut Value,
    item: &WorkItem,
    meta: Option<&ItemOutcomeMeta>,
    now_ms: i64,
) {
    let Some(obj) = item_json.as_object_mut() else {
        return;
    };
    let req_at = meta
        .map(|m| m.requested_at.as_str())
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            item.requests
                .iter()
                .filter_map(|r| (!r.at.trim().is_empty()).then_some(r.at.as_str()))
                .min()
        })
        .unwrap_or(item.created_at.as_str());
    obj.insert("requestedAt".to_string(), json!(req_at));
    let end_ms = meta
        .and_then(|m| parse_iso_ms(&m.verified_at))
        .or_else(|| item.finished_at.as_deref().and_then(parse_iso_ms))
        .unwrap_or(now_ms);
    if let Some(start_ms) = parse_iso_ms(req_at) {
        obj.insert(
            "elapsedSinceRequestMs".to_string(),
            json!(end_ms.saturating_sub(start_ms)),
        );
    }
    if let Some(m) = meta {
        if !m.target.trim().is_empty() {
            obj.insert("target".to_string(), json!(m.target));
        }
        if !m.done_when.trim().is_empty() {
            obj.insert("doneWhen".to_string(), json!(m.done_when));
        }
        obj.insert(
            "scopeVersion".to_string(),
            json!(m.effective_scope_version()),
        );
        if !m.scope_note.trim().is_empty() {
            obj.insert("scopeNote".to_string(), json!(m.scope_note));
            obj.insert("scopeUpdatedAt".to_string(), json!(m.scope_updated_at));
        }
        if !m.verified_at.trim().is_empty() {
            obj.insert("verifiedAt".to_string(), json!(m.verified_at));
        }
        if m.target_unmet_after_landed(&item.landed) {
            obj.insert("targetUnmet".to_string(), json!(true));
        }
        if !m.milestones.is_empty() {
            obj.insert("milestones".to_string(), json!(m.milestones));
        }
    } else {
        obj.insert("scopeVersion".to_string(), json!(1));
    }
}

/// An open pipeline item that needs a coordinator wake because it has no active owner.
#[derive(Clone, Debug)]
pub struct UnownedPipelineAlert {
    pub item_ref: String,
    pub title: String,
    pub target: String,
    pub reason: String,
    pub signature: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct WakeDedupRecord {
    sig: String,
    sent_at_ms: i64,
}

fn read_wake_dedup_records(db: &Connection, key: &str) -> HashMap<String, WakeDedupRecord> {
    let Ok(val) = read_metadata(db, key) else {
        return HashMap::new();
    };
    val.as_object()
        .map(|obj| {
            obj.iter()
                .filter_map(|(k, v)| {
                    if let Some(s) = v.as_str() {
                        Some((
                            k.clone(),
                            WakeDedupRecord {
                                sig: s.to_string(),
                                sent_at_ms: 0,
                            },
                        ))
                    } else if let Some(sig) = v.get("sig").and_then(Value::as_str) {
                        Some((
                            k.clone(),
                            WakeDedupRecord {
                                sig: sig.to_string(),
                                sent_at_ms: v.get("sentAtMs").and_then(Value::as_i64).unwrap_or(0),
                            },
                        ))
                    } else {
                        None
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

fn write_wake_dedup_records(db: &Connection, key: &str, map: &HashMap<String, WakeDedupRecord>) {
    let mut obj = Map::new();
    for (k, v) in map {
        obj.insert(k.clone(), json!({ "sig": v.sig, "sentAtMs": v.sent_at_ms }));
    }
    let _ = write_metadata(db, key, &Value::Object(obj));
}

fn read_wake_dedup(db: &Connection, key: &str) -> HashMap<String, String> {
    let Ok(val) = read_metadata(db, key) else {
        return HashMap::new();
    };
    val.as_object()
        .map(|obj| {
            obj.iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                .collect()
        })
        .unwrap_or_default()
}

fn write_wake_dedup(db: &Connection, key: &str, map: &HashMap<String, String>) {
    let mut obj = Map::new();
    for (k, v) in map {
        obj.insert(k.clone(), json!(v));
    }
    let _ = write_metadata(db, key, &Value::Object(obj));
}

/// Finds open v2 work items that have sat unowned (zero active threads, zero open asks, zero
/// active waits, and no open unanswered question Live page) for at least
/// `unowned_pipeline_wake_ms()`, deduplicated by unchanged state digest AND rate-limited by a
/// 30-minute per-item cooldown (`unowned_pipeline_cooldown_ms()`, Q1132) so passive touches or
/// brief flickers never trigger wake storms.
pub fn find_unowned_pipeline_alerts(
    gxserver_state_dir: &std::path::Path,
    db: &Connection,
    coord: &SessionKey,
    items: &[WorkItem],
    active_local_threads: &HashSet<SessionKey>,
    active_remote_threads: &HashSet<(String, String, String)>,
    now_ms: i64,
) -> Vec<UnownedPipelineAlert> {
    let threshold_ms = unowned_pipeline_wake_ms();
    let cooldown_ms = unowned_pipeline_cooldown_ms();
    let outcomes = read_item_outcomes(db, coord);
    let open_live_pages =
        super::work::open_question_live_pages_for_coordinator(gxserver_state_dir, db, coord);
    let mut dedup = read_wake_dedup_records(db, UNOWNED_WAKE_KEY);
    let mut alerts = Vec::new();
    let mut active_dedup_keys: HashSet<String> = HashSet::new();
    let coord_prefix = format!("{}:{}:", coord.0, coord.1);

    for item in items {
        if item.dropped_at.is_some() || item.for_thread {
            continue;
        }
        let meta = outcomes.get(&item.number);
        let is_finished = item.finished_at.is_some() || item.status == "finished";
        let unmet_target =
            is_finished && meta.is_some_and(|m| m.target_unmet_after_landed(&item.landed));

        // Only consider:
        // (a) finished items whose target device still needs rebuild/verification (`--landed main`
        //     with a non-main `target`), OR
        // (b) open `moving` items (not parked/later/waiting) with zero active threads/asks/waits.
        if !unmet_target && (is_finished || item.status != "moving") {
            continue;
        }

        // Skip items that have an open ask waiting on the user.
        if item.asks.iter().any(|ask| ask.is_open() && !ask.withdrawn) {
            continue;
        }
        // CDXC:Coordinators 2026-12-15 FIX:
        // Skip open `moving` items that already have an unanswered, non-retired question Live page
        // attached (either via `item.links` or via an attached thread in `session_chat_resources`).
        // Previously the ~2-minute sweep falsely woke `Ghostex PM v2` on W464 (3 times) and W470
        // while the user's Live page was already open in Inbox > Pings, prompting the coordinator
        // to run `item edit --status needs-you` and create a duplicate bare Done/Reply Ping card.
        if !unmet_target
            && super::work::open_question_live_page_tag_on_item(
                gxserver_state_dir,
                item,
                Some(&open_live_pages),
            )
            .is_some()
        {
            continue;
        }
        // Skip items that still have an open child item running.
        let has_open_child = items.iter().any(|ch| {
            ch.parent_number == Some(item.number)
                && ch.dropped_at.is_none()
                && ch.finished_at.is_none()
                && ch.status != "finished"
        });
        if has_open_child {
            continue;
        }
        // Skip items with any active local or remote thread currently attached.
        let has_active_thread = item.threads.iter().any(|t| {
            if t.server_id.is_empty() {
                active_local_threads.contains(&(t.project_id.clone(), t.session_id.clone()))
            } else {
                active_remote_threads.contains(&(
                    t.server_id.clone(),
                    t.project_id.clone(),
                    t.session_id.clone(),
                ))
            }
        });
        if has_active_thread {
            continue;
        }

        // Check how long this item has been sitting without an owner.
        let idle_since_ms = if unmet_target {
            item.finished_at
                .as_deref()
                .and_then(parse_iso_ms)
                .or_else(|| parse_iso_ms(&item.updated_at))
        } else {
            // Most recent user answer or item update timestamp.
            let latest_answer_ms = item
                .asks
                .iter()
                .filter_map(|a| a.settled_at.as_deref().and_then(parse_iso_ms))
                .max();
            let updated_ms = parse_iso_ms(&item.updated_at);
            match (latest_answer_ms, updated_ms) {
                (Some(a), Some(u)) => Some(a.max(u)),
                (a, u) => a.or(u),
            }
        };
        let Some(since_ms) = idle_since_ms else {
            continue;
        };
        if now_ms.saturating_sub(since_ms) < threshold_ms {
            continue;
        }

        let item_ref = item.reference();
        let dedup_key = format!("{coord_prefix}{item_ref}");
        let target = meta.map(|m| m.target.clone()).unwrap_or_default();
        let latest_answer_at = item
            .asks
            .iter()
            .filter_map(|a| a.settled_at.as_deref())
            .max()
            .unwrap_or("");
        // Stable state digest (omitting benign `updated_at` churn from passive notes) paired with
        // a 30-minute cooldown so one unowned item cannot wake the coordinator repeatedly (Q1132).
        let signature = format!(
            "{}:{}:{}:{}:{}",
            if unmet_target { "target" } else { "unowned" },
            item.status,
            target.trim(),
            item.finished_at.as_deref().unwrap_or(""),
            latest_answer_at,
        );
        active_dedup_keys.insert(dedup_key.clone());
        if let Some(seen) = dedup.get(&dedup_key) {
            let within_cooldown =
                seen.sent_at_ms > 0 && now_ms.saturating_sub(seen.sent_at_ms) < cooldown_ms;
            if seen.sig == signature || within_cooldown {
                continue;
            }
        }

        let reason = if unmet_target {
            format!(
                "merged to main, but target \"{}\" is not yet rebuilt/verified",
                target
            )
        } else {
            let all_children_done = items.iter().any(|ch| {
                ch.parent_number == Some(item.number)
                    && ch.dropped_at.is_none()
                    && (ch.finished_at.is_some() || ch.status == "finished")
            });
            let answered_recently = item
                .asks
                .iter()
                .any(|a| !a.withdrawn && !a.answered.trim().is_empty());
            if all_children_done {
                "all child items finished; parent is ready to advance or close".to_string()
            } else if answered_recently {
                "user answered an ask, but no active worker has picked up the next step".to_string()
            } else {
                "open in-progress item has no active thread, open ask, or wait".to_string()
            }
        };

        dedup.insert(
            dedup_key,
            WakeDedupRecord {
                sig: signature.clone(),
                sent_at_ms: now_ms,
            },
        );
        alerts.push(UnownedPipelineAlert {
            item_ref,
            title: item.title.clone(),
            target,
            reason,
            signature,
        });
    }

    // Keep entries while the item is still unowned OR still inside its 30-minute cooldown so a
    // brief status flicker cannot reset the cooldown.
    let before = dedup.len();
    dedup.retain(|k, entry| {
        !k.starts_with(&coord_prefix)
            || active_dedup_keys.contains(k)
            || (entry.sent_at_ms > 0 && now_ms.saturating_sub(entry.sent_at_ms) < cooldown_ms)
    });
    if !alerts.is_empty() || dedup.len() != before {
        write_wake_dedup_records(db, UNOWNED_WAKE_KEY, &dedup);
    }
    alerts
}

/// Finds open `waiting` items whose `--until` date is due (`<= today`), deduplicated per
/// `(coord, item_ref, until)` so each due date wakes the coordinator once.
pub fn find_due_date_wait_alerts(
    db: &Connection,
    coord: &SessionKey,
    items: &[WorkItem],
    now: DateTime<Utc>,
) -> Vec<(String, String, String)> {
    let mut dedup = read_wake_dedup(db, DUE_DATE_WAKE_KEY);
    let coord_prefix = format!("{}:{}:", coord.0, coord.1);
    let mut active_keys: HashSet<String> = HashSet::new();
    let mut due: Vec<(String, String, String)> = Vec::new();
    // MEM-4: align due-date wake checks with `work.rs::until_due_days` in Local timezone.
    let today = now.with_timezone(&chrono::Local).date_naive();

    for item in items {
        if item.dropped_at.is_some() || item.finished_at.is_some() || item.status != "waiting" {
            continue;
        }
        for wait in &item.waits {
            let until = wait.until.trim();
            if until.is_empty() {
                continue;
            }
            let is_due = if let Ok(dt) = DateTime::parse_from_rfc3339(until) {
                dt.with_timezone(&Utc) <= now
            } else if let Ok(date) = chrono::NaiveDate::parse_from_str(until, "%Y-%m-%d") {
                date <= today
            } else {
                false
            };
            if !is_due {
                continue;
            }
            let item_ref = item.reference();
            let key = format!("{coord_prefix}{item_ref}");
            active_keys.insert(key.clone());
            if dedup.get(&key).is_some_and(|seen| seen == until) {
                continue;
            }
            dedup.insert(key, until.to_string());
            due.push((item_ref, item.title.clone(), until.to_string()));
            break;
        }
    }

    let before = dedup.len();
    dedup.retain(|k, _| !k.starts_with(&coord_prefix) || active_keys.contains(k));
    if !due.is_empty() || dedup.len() != before {
        write_wake_dedup(db, DUE_DATE_WAKE_KEY, &dedup);
    }
    due
}

/// The cue of a remote thread that ended its turn waiting for something.
pub const REMOTE_WAITING_CUE: &str = "said it was waiting on an async step and never resumed";

/// Lightweight idle-cue classifier for remote threads (parity with local `idle_wait.rs` without
/// touching `idle_wait.rs`, keeping W181 isolated from W205/#1603).
/// Returns `Some(reason)` when a remote thread's last assistant message indicates unfinished
/// intention ("next I will...", "waiting on...", trailing colon) so the remote supervisor can
/// track idle rounds and nudge/wake on stall.
pub fn classify_remote_idle_cue(last_assistant_text: &str) -> Option<&'static str> {
    let trimmed = last_assistant_text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let tail: String = trimmed
        .chars()
        .rev()
        .take(400)
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    let lower = tail.to_ascii_lowercase();
    let last_line = lower
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .map(str::trim)
        .unwrap_or_default();
    if last_line.ends_with(':') {
        return Some("ended mid-thought with a trailing colon");
    }
    const WAITING_CUES: &[&str] = &[
        "waiting for the build",
        "waiting on the build",
        "waiting for ci",
        "waiting on ci",
        "waiting for tests",
        "waiting for it to finish",
        "i'll wait for",
        "i will wait for",
        "once it finishes",
        "once that finishes",
    ];
    if WAITING_CUES.iter().any(|cue| lower.contains(cue)) {
        return Some(REMOTE_WAITING_CUE);
    }
    const CARRYING_ON_CUES: &[&str] = &[
        "now i'll ",
        "now i will ",
        "next i'll ",
        "next i will ",
        "let me now ",
        "going to run ",
        "continuing with ",
        "moving on to ",
    ];
    if CARRYING_ON_CUES.iter().any(|cue| last_line.contains(cue)) {
        return Some("said it was about to continue and stopped");
    }
    None
}
