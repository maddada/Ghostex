//! Persisted compaction counting and quiet-point handoff policy hints for coordinators, Chiefs,
//! and GBots (GitHub #1604).
//!
//! CDXC:Coordinators 2026-12-13 WHY:
//! GitHub #1604 reported that teams had to maintain an external hook to count compactions against
//! their quiet-point handoff rule (e.g. hand off after 3 compactions) because gxserver kept only a
//! last-seen compaction row watermark in `coordinatorDrift` and an in-memory auto-compaction
//! tracker that reset on restart. Storing a deduplicated monotonic counter in
//! `role_compaction_counters` survives restarts and surfaces a non-destructive handoff hint at
//! quiet points without touching idle-wait semantics (#1603).

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use super::records::{now_iso, SessionKey};
use super::v2_rollout::coordinator_idle_state;
use crate::domain::{DomainRepository, DomainStateError};

/// Persisted compaction counter row for one session.
#[derive(Clone, Debug, Default)]
pub struct CompactionCounter {
    pub compaction_count: u64,
    pub last_compaction_id: Option<String>,
    pub last_compacted_at: Option<String>,
    pub max_compactions_policy: Option<u32>,
    pub suggested_at: Option<String>,
}

fn sql_error(err: rusqlite::Error) -> DomainStateError {
    DomainStateError {
        code: "internalError",
        message: format!("SQLite compaction counter error: {err}"),
    }
}

/// Reads the persisted compaction counter row for `key` (returns defaults when no row exists).
pub fn read_compaction_counter(db: &Connection, key: &SessionKey) -> CompactionCounter {
    db.query_row(
        "SELECT compactionCount, lastCompactionId, lastCompactedAt, maxCompactionsPolicy, suggestedAt \
         FROM role_compaction_counters WHERE projectId = ?1 AND sessionId = ?2",
        params![key.0, key.1],
        |row| {
            let count: i64 = row.get(0)?;
            let policy: Option<i64> = row.get(3)?;
            Ok(CompactionCounter {
                compaction_count: count.max(0) as u64,
                last_compaction_id: row.get(1)?,
                last_compacted_at: row.get(2)?,
                max_compactions_policy: policy.filter(|v| *v > 0).map(|v| v as u32),
                suggested_at: row.get(4)?,
            })
        },
    )
    .optional()
    .ok()
    .flatten()
    .unwrap_or_default()
}

/// Records an observed compaction for `key`. When `boundary_id` matches the already recorded
/// `lastCompactionId`, this is a no-op so repeated transcript scans or restarts never double-count.
pub fn record_compaction_observed(
    db: &Connection,
    key: &SessionKey,
    boundary_id: Option<&str>,
) -> u64 {
    let existing = read_compaction_counter(db, key);
    let clean_id = boundary_id.map(str::trim).filter(|s| !s.is_empty());
    if let (Some(id), Some(prev)) = (clean_id, existing.last_compaction_id.as_deref()) {
        if id == prev {
            return existing.compaction_count;
        }
    }
    let next_count = existing.compaction_count.saturating_add(1);
    let now = now_iso();
    let next_id = clean_id
        .map(str::to_string)
        .or_else(|| Some(format!("compact-{next_count}-{now}")));
    let _ = db.execute(
        "INSERT INTO role_compaction_counters \
            (projectId, sessionId, compactionCount, lastCompactionId, lastCompactedAt, maxCompactionsPolicy, suggestedAt, updatedAt) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?5) \
         ON CONFLICT(projectId, sessionId) DO UPDATE SET \
            compactionCount = excluded.compactionCount, \
            lastCompactionId = excluded.lastCompactionId, \
            lastCompactedAt = excluded.lastCompactedAt, \
            updatedAt = excluded.updatedAt",
        params![
            key.0,
            key.1,
            next_count as i64,
            next_id,
            now,
            existing.max_compactions_policy.map(|v| v as i64),
            existing.suggested_at,
        ],
    );
    next_count
}

/// Persists `lastCompactedAt` when supervisor-driven compaction finishes without changing
/// `compactionCount` or `lastCompactionId` (transcript boundary tracking still owns the monotonic
/// count, while `CoordinatorCompactionTracker` reads `lastCompactedAt` across server restarts so
/// cooldown guards never reset; CDXC:Coordinators 2026-12-27 Q1135 RT-2).
pub fn touch_last_compacted_at(db: &Connection, key: &SessionKey) {
    let existing = read_compaction_counter(db, key);
    let now = now_iso();
    let _ = db.execute(
        "INSERT INTO role_compaction_counters \
            (projectId, sessionId, compactionCount, lastCompactionId, lastCompactedAt, maxCompactionsPolicy, suggestedAt, updatedAt) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?5) \
         ON CONFLICT(projectId, sessionId) DO UPDATE SET \
            lastCompactedAt = excluded.lastCompactedAt, \
            updatedAt = excluded.updatedAt",
        params![
            key.0,
            key.1,
            existing.compaction_count as i64,
            existing.last_compaction_id,
            now,
            existing.max_compactions_policy.map(|v| v as i64),
            existing.suggested_at,
        ],
    );
}

/// Sets or clears the per-session compaction handoff threshold (`None` clears it).
pub fn set_compaction_policy(
    db: &Connection,
    key: &SessionKey,
    max_compactions: Option<u32>,
) -> Result<CompactionCounter, DomainStateError> {
    let existing = read_compaction_counter(db, key);
    let now = now_iso();
    let policy_val = max_compactions.filter(|v| *v > 0).map(|v| v as i64);
    db.execute(
        "INSERT INTO role_compaction_counters \
            (projectId, sessionId, compactionCount, lastCompactionId, lastCompactedAt, maxCompactionsPolicy, suggestedAt, updatedAt) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
         ON CONFLICT(projectId, sessionId) DO UPDATE SET \
            maxCompactionsPolicy = excluded.maxCompactionsPolicy, \
            updatedAt = excluded.updatedAt",
        params![
            key.0,
            key.1,
            existing.compaction_count as i64,
            existing.last_compaction_id,
            existing.last_compacted_at,
            policy_val,
            existing.suggested_at,
            now,
        ],
    )
    .map_err(sql_error)?;
    Ok(read_compaction_counter(db, key))
}

/// Effective compaction handoff threshold: explicit session policy first, then attached role
/// address `policyJson.maxCompactions` if any.
pub fn effective_max_compactions_policy(db: &Connection, key: &SessionKey) -> Option<u32> {
    let counter = read_compaction_counter(db, key);
    if counter.max_compactions_policy.is_some() {
        return counter.max_compactions_policy;
    }
    super::role_addresses::role_policy_max_compactions_for_target(db, key)
}

/// Evaluates whether this coordinator/role has hit its compaction handoff threshold and is
/// currently at a quiet point (never mutates or forces a handoff automatically).
pub fn compaction_handoff_status(
    db: &Connection,
    repository: &DomainRepository<'_>,
    key: &SessionKey,
) -> Value {
    let counter = read_compaction_counter(db, key);
    let max_policy = counter
        .max_compactions_policy
        .or_else(|| super::role_addresses::role_policy_max_compactions_for_target(db, key));
    let idle = coordinator_idle_state(db, repository, key);
    let threshold_reached =
        max_policy.is_some_and(|limit| counter.compaction_count >= limit as u64);
    let suggest_handoff = threshold_reached && idle.idle;
    let reason = if !threshold_reached {
        None
    } else if idle.idle {
        Some(format!(
            "Reached {} compaction(s) (policy limit {}) and currently at a quiet point; ready for a verified handoff.",
            counter.compaction_count,
            max_policy.unwrap_or(0)
        ))
    } else {
        Some(format!(
            "Reached {} compaction(s) (policy limit {}); waiting for a quiet point ({} busy thread(s)).",
            counter.compaction_count,
            max_policy.unwrap_or(0),
            idle.busy_threads.len()
        ))
    };
    json!({
        "compactionCount": counter.compaction_count,
        "lastCompactedAt": counter.last_compacted_at,
        "maxCompactionsPolicy": max_policy,
        "thresholdReached": threshold_reached,
        "quietNow": idle.idle,
        "busyCoordinator": idle.busy_coordinator,
        "busyThreadCount": idle.busy_threads.len(),
        "suggestHandoff": suggest_handoff,
        "reason": reason,
    })
}
