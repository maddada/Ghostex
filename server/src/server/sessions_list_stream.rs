//! The phone's pushed sessions list: `/api/events?stream=sessionsList`.
//!
//! CDXC:StateSync 2026-11-12 DECISION:
//! The user chose to push the phone's sessions list over its link instead of the 5 s SSH poll ("push the sessions list over the existing socket"), adding "let's please not break things on older versions at all, so we might need to keep both". Measured on a test computer with 32 sessions: the poll moved about 460 KiB a minute while nothing changed, 99% of an idle phone's traffic. So a socket opened on this stream gets the whole mobile summary once (the value `ghostex sessions --json --mobile-summary` prints, built by the same code), then only what changed: top-level fields set or removed, sessions added, changed or removed, and the order when it moved. A phone opens it only when `ghostex server endpoint` lists `sessionsListStream`; every other phone, and this phone against an older computer, keeps the SSH poll unchanged.
//!
//! CDXC:StateSync 2026-11-12 WHY:
//! While an agent works the summary changes every one to two seconds (`gitStatus` of every session in its project, `lastInteractionAt`), so pushing the whole list on each change cost more than the poll (564 KB in 40 s against 47 KB as patches). Patches leave at most every [`MIN_PUSH_GAP_MS`]. The summary is rebuilt on real presentation/session/project/overlay/settings changes (exact 15-table + `global_sidebar_commands` write generations, `PresentationSnapshotOverlays`, event-hub presentation counter, model pins, and settings file stamp — ignoring unrelated WAL writes such as chat resources, message numbers, deliveries, and handovers) and checked at least every [`REBUILD_MS`] for external repair passes and wall-clock-dependent fields, built in-process directly from `AppState` and the shared presentation snapshot cache with zero loopback HTTP traffic. A quiet list still sends a small `sessionsListAlive` every [`ALIVE_MS`], so the phone can tell a quiet list from a socket iOS suspended.
//! SEE-ALSO: `GXSERVER_EVENTS_STREAM_SESSIONS_LIST` in packages/gx-protocol/src/lib.rs, `ENDPOINT_CAPABILITIES` in server/src/cli.rs, apps/mobile/app/src/inventory/summaryStream.ts (the phone's twin, which applies the patches).

use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, UNIX_EPOCH};

use serde::Deserialize;
use serde_json::{json, Map, Value};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::domain::DomainRepository;
use crate::events::EventClientSender;
use crate::ghostex_cli::sessions::{
    apply_flow_lanes_from_snapshot, assemble_cli_session_list_in_process,
    assemble_mobile_summary_map, compact_mobile_sidebar_hud, swap_chosen_icons_for_refs,
    swap_icons_for_refs,
};
use crate::presentation::{presentation_db_write_track, DbFileStamp, PresentationSnapshotOverlays};
use crate::server::{
    all_snapshot_sessions_fresh, has_fresh_full_repair,
    read_cached_full_presentation_snapshot_in_sequence_with_prefetched, read_db_data_version,
    read_presentation_snapshot_in_sequence, run_due_full_repair_passes, run_due_repair_passes,
    strip_snapshot_icons_to_refs, try_get_cached_full_presentation_snapshot_in_sequence, AppState,
};
use crate::storage::open_gxserver_database;

use super::sessions_list_history::{ListHistory, ListPosition};

const CHECK_MS: u64 = 1_000;
const REBUILD_MS: u64 = 5_000;
/// Upper bound on renewing an idle cached summary via `check_repairs_only` without performing an
/// in-process rebuild. Keeps unrelated WAL writes and idle sockets at ~0 CPU while guaranteeing
/// that an out-of-process/unhooked SQLite write after unrelated pooled activity (or an external
/// CLI config change such as Hermes/OpenCode) cannot stay stale indefinitely.
const MAX_IDLE_REUSE_MS: u64 = 30_000;
const MIN_PUSH_GAP_MS: u64 = 2_000;
const ALIVE_MS: u64 = 20_000;

pub(crate) const SUMMARY_FRAME: &str = "sessionsListSummary";
pub(crate) const PATCH_FRAME: &str = "sessionsListPatch";
pub(crate) const ALIVE_FRAME: &str = "sessionsListAlive";
/// The first list of a socket opened with a `position` this gxserver knows: what changed since then,
/// in the form of a patch (sessions_list_history.rs).
pub(crate) const RESUMED_FRAME: &str = "sessionsListResumed";
/// CDXC:StateSync 2026-11-12 DECISION:
/// The user asked to fold the phone's Cloud Boxes list into the same push ("ride the same push, same capability rules"): the phone asked every computer `POST /api/cloudBoxes {action: list}` every 5 s, which became its most frequent call once the sessions list was pushed. The stream sends that action's answer whenever it differs from the last one sent (at the summary's cadence), and a phone takes it only from a computer that lists `cloudBoxesPush`; others keep the poll.
pub(crate) const CLOUD_BOXES_FRAME: &str = "cloudBoxesList";
/// The one client message: build the list now and answer with its patch (or an alive frame) carrying
/// the same `requestId`, for a phone that needs a list read after something it just did.
pub(crate) const READ_MESSAGE: &str = "readSessionsList";

/// What a socket asked its list to have beside what every phone gets.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct SummaryShape {
    /// `iconRefs=1`: projects carry `discoveredIconRef`.
    pub(crate) icon_refs: bool,
    /// `chosenIconRefs=1`: and `iconRef` for the icon chosen for them.
    pub(crate) chosen_icon_refs: bool,
    /// `recentPreview=1`.
    pub(crate) recent_preview: bool,
    /// `flowLanes=1`: the phone's list is set to Ghostex Flow (ghostex_cli/sessions/flow_lanes.rs).
    pub(crate) flow_lanes: bool,
}

impl SummaryShape {
    fn slot_index(self) -> usize {
        8 * usize::from(self.chosen_icon_refs)
            + 4 * usize::from(self.flow_lanes)
            + 2 * usize::from(self.icon_refs)
            + usize::from(self.recent_preview)
    }
}

/// Per-`AppState` shared cache of the 16 `SummaryShape` slots so connected phones share builds
/// while independent test daemons never collide or retain static cache memory after drop.
#[derive(Default)]
pub(crate) struct SessionsListCache {
    slots: [tokio::sync::Mutex<Option<BuiltSummary>>; 16],
    /// When each part of a shape's list last changed (sessions_list_history.rs).
    histories: [std::sync::Mutex<ListHistory>; 16],
    resolved_db_path: OnceLock<String>,
    #[cfg(test)]
    cursor_config_path_override: std::sync::Mutex<Option<std::path::PathBuf>>,
    #[cfg(test)]
    keyed_fallbacks: std::sync::atomic::AtomicU64,
}

/// One socket's list stream; dropping it stops the task.
pub(crate) struct SessionsListStream {
    task: JoinHandle<()>,
    reads: mpsc::UnboundedSender<Value>,
}

impl SessionsListStream {
    pub(crate) fn start(
        state: Arc<AppState>,
        outbound: EventClientSender,
        shape: SummaryShape,
        resume: Option<ListPosition>,
    ) -> Self {
        let (reads, read_rx) = mpsc::unbounded_channel();
        let task = tokio::spawn(run(state, outbound, read_rx, shape, resume));
        Self { task, reads }
    }

    /// Handles a client message on this stream; anything but [`READ_MESSAGE`] is ignored.
    pub(crate) fn client_message(&self, message: &Value) {
        if message.get("type").and_then(Value::as_str) != Some(READ_MESSAGE) {
            return;
        }
        let request_id = message.get("requestId").cloned().unwrap_or(Value::Null);
        let _ = self.reads.send(request_id);
    }
}

impl Drop for SessionsListStream {
    fn drop(&mut self) {
        self.task.abort();
    }
}

type Summary = Arc<Map<String, Value>>;

#[derive(Clone, Debug, PartialEq, Eq)]
struct FileMetaStamp {
    modified_nanos: u128,
    len: u64,
    #[cfg(unix)]
    ino: u64,
    #[cfg(unix)]
    ctime: i64,
    #[cfg(unix)]
    ctime_nsec: i64,
}

impl FileMetaStamp {
    fn read(path: &Path) -> Option<Self> {
        let meta = std::fs::metadata(path).ok()?;
        let modified_nanos = meta
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |elapsed| elapsed.as_nanos());
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            Some(Self {
                modified_nanos,
                len: meta.len(),
                ino: meta.ino(),
                ctime: meta.ctime(),
                ctime_nsec: meta.ctime_nsec(),
            })
        }
        #[cfg(not(unix))]
        {
            Some(Self {
                modified_nanos,
                len: meta.len(),
            })
        }
    }
}

/// Exact invalidation fingerprint for `sessionsList` stream builds.
///
/// Tracks every SQLite table read by `sessionsList` (the 15 presentation snapshot tables plus
/// `global_sidebar_commands`), all 15 in-memory `PresentationSnapshotOverlays`, the event hub's
/// presentation-relevant broadcast counter, presentation revision writes, remembered default model
/// pins, Cursor CLI config, shared settings file, and (for `flowLanes=1`) `client-storage.sqlite3`.
/// Unrelated WAL writes (chat resources, message numbers, send ledgers, message deliveries,
/// session handovers, WAL checkpoints) and `sessionChat*` frames do not move this stamp.
#[derive(Clone, Debug, PartialEq, Eq)]
struct StreamStamp {
    db_path: String,
    server_id: String,
    presentation_db_write_gen: u64,
    presentation_active_writers: usize,
    global_sidebar_commands_write_gen: u64,
    global_sidebar_commands_active_writers: usize,
    presentation_changes: u64,
    presentation_revision_gen: u64,
    overlays: PresentationSnapshotOverlays,
    model_pins_gen: u64,
    cursor_config_stamp: Option<FileMetaStamp>,
    workspaces_enabled: bool,
    settings_stamp: Option<FileMetaStamp>,
    flow_client_storage_stamp: Option<DbFileStamp>,
}

impl StreamStamp {
    fn is_cacheable(&self) -> bool {
        self.presentation_active_writers == 0 && self.global_sidebar_commands_active_writers == 0
    }
}

struct CapturedStamp {
    stamp: StreamStamp,
    /// `any_pooled_write_gen` captured before `db_stamp`. While unchanged, a `db_stamp` mismatch
    /// proves an unpooled or external SQLite writer modified `state.db`, invalidating the cached
    /// summary immediately without coupling it to unrelated pooled WAL writes.
    any_pooled_write_gen: u64,
    db_stamp: DbFileStamp,
}

struct BuiltSummary {
    stamp: StreamStamp,
    any_pooled_write_gen: u64,
    db_stamp: DbFileStamp,
    has_clock_dependent_rows: bool,
    origin_at: u64,
    at: u64,
    summary: Summary,
    position: Option<ListPosition>,
}

impl BuiltSummary {
    /// Pure in-memory check of whether this cached summary still matches `captured`.
    /// Returns `Ok(true)` on a valid hit, `Ok(false)` when tracked generations/overlays/settings
    /// changed, and `Err(())` when an external/unpooled SQLite write changed `state.db` while
    /// `any_pooled_write_gen` stood still (caller must evict this entry immediately so a later
    /// unrelated pooled write cannot resurrect it).
    fn check_fresh(&self, captured: &CapturedStamp) -> Result<bool, ()> {
        if !captured.stamp.is_cacheable() || self.stamp != captured.stamp {
            return Ok(false);
        }
        if self.any_pooled_write_gen == captured.any_pooled_write_gen
            && captured.db_stamp != self.db_stamp
        {
            return Err(());
        }
        Ok(true)
    }

    fn within_idle_reuse_bound(&self, now: u64) -> bool {
        now.saturating_sub(self.origin_at) < MAX_IDLE_REUSE_MS
    }
}

fn cursor_config_path_for(state: &AppState) -> std::path::PathBuf {
    #[cfg(test)]
    if let Some(path) = state
        .sessions_list_cache
        .cursor_config_path_override
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
    {
        return path;
    }
    let _ = state;
    crate::agent_model_pins::cursor_cli_config_path()
}

async fn resolve_db_path(state: &Arc<AppState>) -> String {
    if let Some(path) = state.sessions_list_cache.resolved_db_path.get() {
        return path.clone();
    }
    let state_clone = state.clone();
    let resolved = crate::server::reading(crate::server::ReadingLane::Lists, move || {
        open_gxserver_database(&state_clone.paths)
            .ok()
            .and_then(|db| db.path().filter(|p| !p.is_empty()).map(str::to_string))
    })
    .await
    .flatten()
    .unwrap_or_else(|| state.paths.state_db_file.to_string_lossy().to_string());
    let _ = state
        .sessions_list_cache
        .resolved_db_path
        .set(resolved.clone());
    resolved
}

fn capture_stamp_blocking(state: &AppState, db_path: &str, shape: SummaryShape) -> CapturedStamp {
    // Read presentation_changes BEFORE write generations and overlays so any change landing
    // mid-capture leaves a pre-change stamp rather than stamping older data as newer.
    let presentation_changes = state.event_hub.presentation_change_count();
    let track = presentation_db_write_track(db_path);
    let presentation_revision_gen = track.revision_write_gen();
    let active_before = track.active_writers();
    let cmd_active_before = track.global_sidebar_commands_active_writers();
    let presentation_db_write_gen = track.presentation_write_gen();
    let global_sidebar_commands_write_gen = track.global_sidebar_commands_write_gen();
    let any_pooled_write_gen = track.any_pooled_write_gen();
    let presentation_active_writers = active_before.max(track.active_writers());
    let global_sidebar_commands_active_writers =
        cmd_active_before.max(track.global_sidebar_commands_active_writers());
    let db_stamp = DbFileStamp::read(db_path);
    let overlays = PresentationSnapshotOverlays::read();
    let model_pins_gen = crate::agent_model_pins::defaults_generation();
    let cursor_config_stamp = FileMetaStamp::read(&cursor_config_path_for(state));
    let workspaces_enabled = crate::workspaces::workspaces_feature_enabled();
    let settings_stamp = FileMetaStamp::read(&crate::shared_settings_file::shared_settings_path(
        &state.paths,
    ));
    let flow_client_storage_stamp = shape.flow_lanes.then(|| {
        let client_storage = state.paths.app_state_dir.join("client-storage.sqlite3");
        DbFileStamp::read(&client_storage.to_string_lossy())
    });
    CapturedStamp {
        stamp: StreamStamp {
            db_path: db_path.to_string(),
            server_id: state.metadata.server_id.clone(),
            presentation_db_write_gen,
            presentation_active_writers,
            global_sidebar_commands_write_gen,
            global_sidebar_commands_active_writers,
            presentation_changes,
            presentation_revision_gen,
            overlays,
            model_pins_gen,
            cursor_config_stamp,
            workspaces_enabled,
            settings_stamp,
            flow_client_storage_stamp,
        },
        any_pooled_write_gen,
        db_stamp,
    }
}

async fn capture_stamp_async(
    state: &Arc<AppState>,
    db_path: &str,
    shape: SummaryShape,
) -> Option<CapturedStamp> {
    let state = state.clone();
    let db_path = db_path.to_string();
    crate::server::reading(crate::server::ReadingLane::Lists, move || {
        capture_stamp_blocking(&state, &db_path, shape)
    })
    .await
}

fn check_repairs_only_blocking(state: &AppState) -> bool {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return true;
    };
    if has_fresh_full_repair(&db) {
        return false;
    }
    let server_id = state.metadata.server_id.as_str();
    let repository = DomainRepository::new(&db, server_id);
    let Ok(revision_before) = crate::presentation::read_presentation_revision(&db) else {
        return true;
    };
    let clean_before = (db.is_autocommit() && crate::domain::sessions_active_writers() == 0)
        .then_some((crate::domain::sessions_write_generation(), revision_before));
    let Ok(sessions) = repository.list_presentation_sessions() else {
        return true;
    };
    run_due_full_repair_passes(
        state,
        &db,
        &repository,
        &sessions,
        "sessions-list-stream-repair-check",
        clean_before,
    )
    .unwrap_or(true)
}

async fn check_repairs_and_capture_stamp(
    state: Arc<AppState>,
    db_path: String,
    shape: SummaryShape,
) -> Option<(bool, Option<CapturedStamp>)> {
    crate::server::reading(crate::server::ReadingLane::Lists, move || {
        let repair_changed = check_repairs_only_blocking(&state);
        let after_repair =
            (!repair_changed).then(|| capture_stamp_blocking(&state, &db_path, shape));
        (repair_changed, after_repair)
    })
    .await
}

struct SharedSummaryHit {
    summary: Summary,
    /// Where this list is in its shape's history; `None` for one that cannot be patched.
    position: Option<ListPosition>,
    origin_at: u64,
    at: u64,
    stamp: StreamStamp,
    any_pooled_write_gen: u64,
    db_stamp: DbFileStamp,
    hud_degraded: bool,
}

async fn shared_summary(
    state: &Arc<AppState>,
    db_path: &str,
    captured: &CapturedStamp,
    shape: SummaryShape,
) -> Option<SharedSummaryHit> {
    // Each wire shape has its own build slot on `AppState`. Patches, sequence numbers and
    // request acknowledgements remain per socket. All filesystem/SQLite work runs off Tokio
    // async workers on the lists' own threads (reading_lane.rs).
    let slot = &state.sessions_list_cache.slots[shape.slot_index()];
    let mut held = slot.lock().await;
    let now = now_ms();
    let mut external_evicted = false;
    if let Some(old) = held.as_mut() {
        match old.check_fresh(captured) {
            Ok(true)
                if now.saturating_sub(old.at) < REBUILD_MS && old.within_idle_reuse_bound(now) =>
            {
                return Some(SharedSummaryHit {
                    summary: old.summary.clone(),
                    position: old.position.clone(),
                    origin_at: old.origin_at,
                    at: old.at,
                    stamp: old.stamp.clone(),
                    any_pooled_write_gen: old.any_pooled_write_gen,
                    db_stamp: old.db_stamp.clone(),
                    hud_degraded: false,
                });
            }
            Ok(true) if !old.has_clock_dependent_rows && old.within_idle_reuse_bound(now) => {
                // `REBUILD_MS` elapsed with zero presentation/overlay/settings changes and no
                // clock-dependent rows (within `MAX_IDLE_REUSE_MS`). Run only the lightweight 5 s
                // repair gate check off-worker; if zmx/sidecars reported no changes and the stamp
                // still matches, reuse the existing summary without rebuilding the full snapshot
                // or JSON tree. Once `MAX_IDLE_REUSE_MS` passes, fall through to one bounded
                // rebuild to re-anchor external/unpooled SQLite writes and external CLI configs.
                if let Some((false, Some(after_repair))) =
                    check_repairs_and_capture_stamp(state.clone(), db_path.to_string(), shape).await
                {
                    if old.check_fresh(&after_repair) == Ok(true) {
                        let refreshed_at = now_ms();
                        old.at = refreshed_at;
                        return Some(SharedSummaryHit {
                            summary: old.summary.clone(),
                            position: old.position.clone(),
                            origin_at: old.origin_at,
                            at: refreshed_at,
                            stamp: old.stamp.clone(),
                            any_pooled_write_gen: old.any_pooled_write_gen,
                            db_stamp: old.db_stamp.clone(),
                            hud_degraded: false,
                        });
                    }
                }
            }
            Ok(true) | Ok(false) => {}
            Err(()) => {
                external_evicted = true;
            }
        }
    }
    if external_evicted {
        *held = None;
    }

    // Re-capture right before building on the same LIFO blocking worker so any write that
    // committed while waiting on `slot` is reflected in the cached entry's pre-build stamp.
    let state_clone = state.clone();
    let db_path_owned = db_path.to_string();
    let (pre, built) = crate::server::reading(crate::server::ReadingLane::Lists, move || {
        let pre = capture_stamp_blocking(&state_clone, &db_path_owned, shape);
        let built = build_in_process_blocking(&state_clone, shape).map(|built| {
            let summary = Arc::new(built.summary);
            // `slot` is held, so lists are noted in the order they were built.
            let position = history(&state_clone, shape).record(&summary);
            (
                summary,
                position,
                built.has_clock_dependent_rows,
                built.hud_degraded,
            )
        });
        (pre, built)
    })
    .await?;
    let (summary, position, has_clock_dependent_rows, hud_degraded) = built?;
    // A cold build can itself take a full refresh interval. Start the freshness window on
    // completion, keeping the pre-build change stamp so any write during the build invalidates.
    // Never cache a transiently HUD-degraded build (e.g. `SQLITE_BUSY` on Global Actions) so the
    // next tick retries HUD enrichment promptly.
    let completed_at = now_ms();
    if pre.stamp.is_cacheable() && !hud_degraded {
        *held = Some(BuiltSummary {
            stamp: pre.stamp.clone(),
            any_pooled_write_gen: pre.any_pooled_write_gen,
            db_stamp: pre.db_stamp.clone(),
            has_clock_dependent_rows,
            origin_at: completed_at,
            at: completed_at,
            summary: summary.clone(),
            position: position.clone(),
        });
    } else {
        *held = None;
    }
    Some(SharedSummaryHit {
        summary,
        position,
        origin_at: completed_at,
        at: completed_at,
        stamp: pre.stamp,
        any_pooled_write_gen: pre.any_pooled_write_gen,
        db_stamp: pre.db_stamp,
        hud_degraded,
    })
}

fn history(state: &AppState, shape: SummaryShape) -> std::sync::MutexGuard<'_, ListHistory> {
    state.sessions_list_cache.histories[shape.slot_index()]
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

struct InProcessSummaryBuild {
    summary: Map<String, Value>,
    has_clock_dependent_rows: bool,
    hud_degraded: bool,
}

fn read_stream_settings(paths: &crate::paths::GxserverPaths) -> Map<String, Value> {
    crate::shared_settings_file::read_shared_settings_arc(paths)
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default()
}

fn snapshot_has_session(snapshot: &Value, session: &Value) -> bool {
    let (Some(project_id), Some(session_id)) = (
        session.get("projectId").and_then(Value::as_str),
        session.get("sessionId").and_then(Value::as_str),
    ) else {
        return false;
    };
    snapshot
        .get("sessions")
        .and_then(Value::as_array)
        .is_some_and(|sessions| {
            sessions.iter().any(|row| {
                row.get("projectId").and_then(Value::as_str) == Some(project_id)
                    && row.get("sessionId").and_then(Value::as_str) == Some(session_id)
            })
        })
}

fn has_clock_dependent_rows(
    raw_sessions: &[Value],
    summary: &Map<String, Value>,
    flow_lanes: bool,
) -> bool {
    if flow_lanes {
        return true;
    }
    let now = chrono::Utc::now().timestamp_millis();
    if raw_sessions.iter().any(|session| {
        if crate::presentation::pending_session_rename_title(session, now).is_some() {
            return true;
        }
        if session.get("snoozedUntil").is_some_and(|v| !v.is_null()) {
            return true;
        }
        let Some(runtime) = session.get("runtimeSettings").and_then(Value::as_object) else {
            return false;
        };
        if runtime.contains_key("sessionChatSnoozedWaits")
            || runtime.contains_key("sessionChatOpenQuestions")
            || runtime.contains_key("sessionChatNeedsYou")
        {
            return true;
        }
        runtime
            .get("agentActivity")
            .and_then(Value::as_object)
            .is_some_and(|activity| {
                activity.get("activity").and_then(Value::as_str) == Some("working")
                    || activity.get("titleSpinnerActive").and_then(Value::as_bool) == Some(true)
                    || activity.get("sessionChatPrompt").is_some()
            })
    }) {
        return true;
    }
    summary
        .get("sessions")
        .and_then(Value::as_array)
        .is_some_and(|sessions| {
            sessions.iter().any(|session| {
                session.get("activity").and_then(Value::as_str) == Some("working")
                    || session.get("awaitingApproval") == Some(&Value::Bool(true))
                    || session.get("waitSnoozed") == Some(&Value::Bool(true))
                    || session.get("backgroundWorkDetectedAt").is_some()
                    || session.get("delayedSendDeadlineAt").is_some()
                    || session.get("delayedSendRemainingLabel").is_some()
                    || session.get("sendWhenAgentStopsActive") == Some(&Value::Bool(true))
                    || session.get("sendWhenAllProjectSessionsStopActive")
                        == Some(&Value::Bool(true))
                    || session.get("closeAfterDone") == Some(&Value::Bool(true))
                    || session.get("closeAfterDoneDeadlineAt").is_some()
            })
        })
}

fn build_in_process_blocking(
    state: &AppState,
    shape: SummaryShape,
) -> Option<InProcessSummaryBuild> {
    let db = open_gxserver_database(&state.paths).ok()?;
    if let Some(path) = db.path().filter(|p| !p.is_empty()) {
        let _ = state
            .sessions_list_cache
            .resolved_db_path
            .set(path.to_string());
    }
    let server_id = state.metadata.server_id.as_str();
    let repository = DomainRepository::new(&db, server_id);

    // 1. Live (non-stopped) sessions, mirroring `/api/listSessions { includeStopped: false }`.
    let mut sessions = repository.list_sessions_excluding_stopped(None).ok()?;
    let live_repaired =
        run_due_repair_passes(state, &db, &repository, &sessions, "sessions-list-stream").ok()?;
    if live_repaired {
        sessions = repository.list_sessions_excluding_stopped(None).ok()?;
    }

    // 2. Shared full presentation snapshot (reusing the in-process cache populated by desktop WS,
    // HTTP `/api/readPresentationSnapshot`, and other `sessionsList` stream shapes).
    let cached = if has_fresh_full_repair(&db) {
        try_get_cached_full_presentation_snapshot_in_sequence(state, &db, server_id)
            .ok()?
            .filter(|cached| all_snapshot_sessions_fresh(&db, &cached.snapshot(false)))
    } else {
        None
    };
    let cached = match cached {
        Some(cached) => cached,
        None => {
            let revision_before = crate::presentation::read_presentation_revision(&db).ok()?;
            let clean_before = (db.is_autocommit()
                && crate::domain::sessions_active_writers() == 0)
                .then_some((crate::domain::sessions_write_generation(), revision_before));
            let data_version_before = read_db_data_version(&db);
            let total_changes_before = db.total_changes();
            let presentation_sessions = repository.list_presentation_sessions().ok()?;
            let sessions_changed = run_due_full_repair_passes(
                state,
                &db,
                &repository,
                &presentation_sessions,
                "sessions-list-stream",
                clean_before,
            )
            .ok()?;
            if sessions_changed {
                sessions = repository.list_sessions_excluding_stopped(None).ok()?;
            }
            let prefetched = (!sessions_changed && db.total_changes() == total_changes_before)
                .then_some((
                    revision_before,
                    data_version_before,
                    total_changes_before,
                    presentation_sessions,
                ));
            read_cached_full_presentation_snapshot_in_sequence_with_prefetched(
                state, &db, server_id, prefetched,
            )
            .ok()?
        }
    };

    let base_snapshot = if shape.icon_refs {
        cached.http_icon_refs_snapshot()
    } else {
        cached.snapshot(false)
    };

    // Rare fallback: if a non-stopped session in an active presentation project has
    // `lifecycleState` = `missing`/`unknown`, is pinned/tagged, and exceeded
    // `select_presentation_sessions`'s per-project cap in the full snapshot, compute the keyed
    // snapshot so output stays 100% identical to `/api/readPresentationSnapshot`. Rows belonging
    // to parked/hidden projects are intentionally absent from `base_snapshot["projects"]` and
    // must not trigger the uncached fallback on every build.
    let fallback_snapshot: Option<Value> = {
        let snapshot_project_ids: std::collections::HashSet<&str> = base_snapshot
            .get("projects")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|project| project.get("projectId").and_then(Value::as_str))
            .collect();
        let missing_capped = sessions.iter().any(|session| {
            !crate::presentation::is_active(session)
                && crate::presentation::should_include_presentation_session(session)
                && session
                    .get("projectId")
                    .and_then(Value::as_str)
                    .is_some_and(|project_id| snapshot_project_ids.contains(project_id))
                && !snapshot_has_session(&base_snapshot, session)
        });
        if missing_capped {
            #[cfg(test)]
            state
                .sessions_list_cache
                .keyed_fallbacks
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let keys: Vec<(String, String)> = sessions
                .iter()
                .filter_map(|session| {
                    Some((
                        session.get("projectId")?.as_str()?.to_string(),
                        session.get("sessionId")?.as_str()?.to_string(),
                    ))
                })
                .collect();
            let revision = crate::presentation::read_presentation_revision(&db).ok()?;
            let keyed_sessions = repository.list_presentation_sessions_for(&keys).ok()?;
            let snap = read_presentation_snapshot_in_sequence(
                state,
                &db,
                server_id,
                revision,
                keyed_sessions,
            )
            .ok()?;
            Some(if shape.icon_refs {
                strip_snapshot_icons_to_refs(&snap)
            } else {
                snap
            })
        } else {
            None
        }
    };
    let snapshot_ref = fallback_snapshot.as_ref().unwrap_or(&base_snapshot);

    // 3. Settings, recent projects, projects metadata, and sidebar HUD — all read in-process.
    let settings = read_stream_settings(&state.paths);
    let actions_on = ghostex_settings_catalog::built_in_extensions::enabled(
        &settings,
        ghostex_settings_catalog::built_in_extensions::ACTIONS,
    );
    let recent_projects = repository.list_recent_projects().ok()?;
    let revision = Value::String(format!("req-{}", uuid::Uuid::new_v4()));

    let (result, mobile_hud, hud_degraded) = repository
        .try_with_project_metadata(|projects| {
            let result = assemble_cli_session_list_in_process(
                projects,
                recent_projects,
                &sessions,
                &revision,
                snapshot_ref,
                shape.chosen_icon_refs,
            );
            let mut hud = crate::sidebar_hud::read_sidebar_hud(projects, None);
            crate::sidebar_hud::annotate_mobile_sidebar_hud_agents(
                &mut hud,
                &state.paths,
                &db,
                projects,
                Some(&settings),
            );
            let (mobile_hud, hud_degraded) = if actions_on {
                // Match legacy `fetch_mobile_sidebar_hud(...).ok()` resilience: if reading Global
                // Actions fails, omit the optional HUD fields instead of failing the session list,
                // and mark the build degraded so it is not cached for 30 s.
                match repository.list_global_sidebar_commands() {
                    Ok(global_commands) => {
                        if let Some(hud_obj) = hud.as_object_mut() {
                            hud_obj.insert(
                                "commandsByProject".to_string(),
                                crate::sidebar_hud::read_sidebar_hud_commands_by_project(projects),
                            );
                            hud_obj.insert(
                                "globalCommands".to_string(),
                                crate::sidebar_hud::read_sidebar_hud_global_commands(
                                    &global_commands,
                                ),
                            );
                        }
                        (Some(compact_mobile_sidebar_hud(&hud, true)), false)
                    }
                    Err(_) => (None, true),
                }
            } else {
                (Some(compact_mobile_sidebar_hud(&hud, false)), false)
            };
            Ok((result, mobile_hud, hud_degraded))
        })
        .ok()?;

    let mut merged = assemble_mobile_summary_map(
        &result,
        &settings,
        mobile_hud.as_ref(),
        actions_on,
        shape.recent_preview,
    );

    // 4. Optional Ghostex Flow lanes (`flowLanes=1`), reading the document and full icon-refs
    // snapshot directly in-process without cloning the JSON Value tree.
    if shape.flow_lanes {
        if let Ok(document) = crate::flow_lanes::read_flow_document(&db) {
            let flow_snapshot_arc = cached.http_icon_refs_snapshot();
            if let Ok(flow_snapshot) = ghostex_gx_core::protocol::PresentationSnapshot::deserialize(
                flow_snapshot_arc.as_ref(),
            ) {
                let settings_value = Value::Object(settings);
                let client_storage = state.paths.app_state_dir.join("client-storage.sqlite3");
                apply_flow_lanes_from_snapshot(
                    &mut merged,
                    &document,
                    server_id,
                    flow_snapshot,
                    &settings_value,
                    &client_storage,
                );
            }
        }
    }

    keep_read_git_fields(&mut merged);
    if shape.icon_refs {
        swap_icons_for_refs(&mut merged);
    }
    if shape.chosen_icon_refs {
        swap_chosen_icons_for_refs(&mut merged);
    }

    let clock_dependent = has_clock_dependent_rows(&sessions, &merged, shape.flow_lanes);
    Some(InProcessSummaryBuild {
        summary: merged,
        has_clock_dependent_rows: clock_dependent,
        hud_degraded,
    })
}

#[cfg(test)]
pub(crate) async fn build_summary_for_test(
    state: Arc<AppState>,
    shape: SummaryShape,
) -> Option<Map<String, Value>> {
    crate::server::reading(crate::server::ReadingLane::Lists, move || {
        build_in_process_blocking(&state, shape)
    })
    .await
    .flatten()
    .map(|b| b.summary)
}

#[cfg(test)]
pub(crate) fn keyed_fallbacks_for_test(state: &AppState) -> u64 {
    state
        .sessions_list_cache
        .keyed_fallbacks
        .load(std::sync::atomic::Ordering::Relaxed)
}

/// The finished list `ghostex sessions --json --mobile-summary` prints, from the same shared build
/// the pushed stream sends.
///
/// CDXC:StateSync 2026-12-30 WHY: the CLI made it out of five calls in three rounds. With 3,000
/// sessions those moved 9.6 MB of JSON between the two processes, parsed it all and printed 3.9 MB,
/// 1.7 to 3.6 s for a list gxserver itself makes in about 0.1 s. Only this computer's own clients
/// may ask (protocol.rs): it is the whole list, as the main token reads it.
pub(crate) const READ_MOBILE_SUMMARY_ENDPOINT: &str = "/api/readMobileSummary";

pub(crate) async fn read_mobile_summary(state: &Arc<AppState>, params: &Value) -> Option<Summary> {
    let asks = |key: &str| params.get(key).and_then(Value::as_bool) == Some(true);
    let shape = SummaryShape {
        icon_refs: asks("iconRefs"),
        chosen_icon_refs: asks("chosenIconRefs"),
        recent_preview: asks("recentPreview"),
        flow_lanes: asks("flowLanes"),
    };
    let db_path = resolve_db_path(state).await;
    let captured = capture_stamp_async(state, &db_path, shape).await?;
    let hit = shared_summary(state, &db_path, &captured, shape).await?;
    // Without its launcher rows the list is not finished: the CLI's own calls try them once more.
    (!hit.hud_degraded).then_some(hit.summary)
}

#[cfg(test)]
pub(crate) async fn shared_summary_for_test(
    state: &Arc<AppState>,
    shape: SummaryShape,
) -> Option<Map<String, Value>> {
    let db_path = resolve_db_path(state).await;
    let captured = capture_stamp_async(state, &db_path, shape).await?;
    shared_summary(state, &db_path, &captured, shape)
        .await
        .map(|hit| (*hit.summary).clone())
}

#[cfg(test)]
pub(crate) async fn slot_is_cached_for_test(state: &Arc<AppState>, shape: SummaryShape) -> bool {
    state.sessions_list_cache.slots[shape.slot_index()]
        .lock()
        .await
        .is_some()
}

#[cfg(test)]
pub(crate) async fn expire_slot_origin_for_test(state: &Arc<AppState>, shape: SummaryShape) {
    let slot = &state.sessions_list_cache.slots[shape.slot_index()];
    let mut held = slot.lock().await;
    if let Some(entry) = held.as_mut() {
        entry.origin_at = entry.origin_at.saturating_sub(MAX_IDLE_REUSE_MS + 1);
    }
}

#[cfg(test)]
pub(crate) fn set_cursor_config_path_for_test(state: &AppState, path: Option<std::path::PathBuf>) {
    *state
        .sessions_list_cache
        .cursor_config_path_override
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = path;
}

#[cfg(test)]
pub(crate) fn stream_stamp_matches_for_test(
    state: &AppState,
    db_path: &str,
    shape: SummaryShape,
    other: &str,
) -> (bool, String) {
    let stamp = capture_stamp_blocking(state, db_path, shape).stamp;
    let rendered = format!("{stamp:?}");
    (rendered == other, rendered)
}

/// CDXC:StateSync 2026-11-12 WHY:
/// A session's `gitStatus` on the stream keeps only `branch`, the one field the phone reads from it (parseSession.ts). Its line counts and `updatedAt` change with every file an agent writes and once a minute for every session of a project, which was most of the list's changes (a 27 KB patch of every row each minute). The SSH command still prints the whole `gitStatus`; a phone that wants more asks for a new capability.
fn keep_read_git_fields(summary: &mut Map<String, Value>) {
    let Some(Value::Array(sessions)) = summary.get_mut("sessions") else {
        return;
    };
    for session in sessions {
        let Some(Value::Object(git)) = session.get_mut("gitStatus") else {
            continue;
        };
        git.retain(|key, _| key == "branch");
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

/// The Cloud Boxes list as `POST /api/cloudBoxes {action: list}` answers it, or None when it fails.
async fn cloud_boxes(state: &Arc<AppState>) -> Option<Value> {
    let mut params = Map::new();
    params.insert("action".into(), json!("list"));
    crate::cloud_boxes::endpoint::dispatch(
        state.clone(),
        &params,
        crate::cloud_boxes::Starter::Agent,
    )
    .await
    .ok()
}

#[crate::one_copy]
async fn run(
    state: Arc<AppState>,
    outbound: EventClientSender,
    mut reads: mpsc::UnboundedReceiver<Value>,
    shape: SummaryShape,
    mut resume: Option<ListPosition>,
) {
    let db_path = resolve_db_path(&state).await;
    let mut pres_rx = state.event_hub.subscribe_presentation_changes();
    let mut sent: Option<Summary> = None;
    let mut sent_boxes: Option<Value> = None;
    let mut seq: u64 = 0;
    let mut built_stamp: Option<StreamStamp> = None;
    let mut built_any_pooled_write_gen: u64 = 0;
    let mut built_db_stamp: Option<DbFileStamp> = None;
    let mut built_origin_at = 0u64;
    let mut built_at = 0u64;
    let mut built_boxes_gen: Option<u64> = None;
    let mut boxes_checked_at = 0u64;
    let mut pushed_at = 0u64;
    let mut sent_at = 0u64;
    let mut coalesced_change = false;
    let mut pending_external_rebuild = false;
    let mut ticker = tokio::time::interval(Duration::from_millis(CHECK_MS));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        let remaining_gap_ms = if sent.is_some() {
            MIN_PUSH_GAP_MS.saturating_sub(now_ms().saturating_sub(pushed_at))
        } else {
            0
        };
        let request_id = tokio::select! {
            read = reads.recv() => match read {
                Some(id) => Some(id),
                None => return,
            },
            _ = ticker.tick() => None,
            Ok(()) = pres_rx.changed(), if sent.is_some() && !coalesced_change => {
                pres_rx.borrow_and_update();
                if now_ms().saturating_sub(pushed_at) < MIN_PUSH_GAP_MS {
                    coalesced_change = true;
                    continue;
                }
                None
            }
            _ = tokio::time::sleep(Duration::from_millis(remaining_gap_ms)), if coalesced_change => {
                coalesced_change = false;
                None
            }
        };
        let now = now_ms();
        let may_push = request_id.is_some() || now.saturating_sub(pushed_at) >= MIN_PUSH_GAP_MS;
        if may_push {
            coalesced_change = false;
            // Mark presentation broadcasts seen BEFORE capturing `stamp` so any broadcast arriving
            // during the build leaves `pres_rx` marked dirty for the next loop iteration.
            pres_rx.borrow_and_update();
        }
        let Some(captured) = capture_stamp_async(&state, &db_path, shape).await else {
            continue;
        };
        let external_db_changed = built_stamp.is_some()
            && built_any_pooled_write_gen == captured.any_pooled_write_gen
            && built_db_stamp
                .as_ref()
                .is_some_and(|expected| captured.db_stamp != *expected);
        if external_db_changed {
            pending_external_rebuild = true;
            // Evict any stale slot immediately so a later unrelated pooled write cannot resurrect it.
            let slot = &state.sessions_list_cache.slots[shape.slot_index()];
            let mut held = slot.lock().await;
            if held.as_ref().is_some_and(|old| {
                old.any_pooled_write_gen == captured.any_pooled_write_gen
                    && captured.db_stamp != old.db_stamp
            }) {
                *held = None;
            }
        }
        let stamp_changed = built_stamp.as_ref() != Some(&captured.stamp)
            || !captured.stamp.is_cacheable()
            || external_db_changed
            || pending_external_rebuild;
        let due = sent.is_none()
            || stamp_changed
            || now.saturating_sub(built_at) >= REBUILD_MS
            || now.saturating_sub(built_origin_at) >= MAX_IDLE_REUSE_MS;

        let boxes_gen = state.event_hub.cloud_boxes_change_count();
        let boxes_due = sent_boxes.is_none()
            || built_boxes_gen != Some(boxes_gen)
            || now.saturating_sub(boxes_checked_at) >= REBUILD_MS;
        let fetch_boxes = (boxes_due && may_push) || request_id.is_some();
        let fetch_summary = due && may_push;

        let mut frame: Option<Value> = None;
        // Side by side, or a phone that just opened the app waits for the boxes before its list is even begun. The
        // boxes still go first: a phone that gets a list without them asks for them.
        let (boxes, built) = tokio::join!(
            async {
                match fetch_boxes {
                    true => cloud_boxes(&state).await,
                    false => None,
                }
            },
            async {
                match fetch_summary {
                    true => shared_summary(&state, &db_path, &captured, shape).await,
                    false => None,
                }
            },
        );
        if fetch_boxes {
            built_boxes_gen = Some(boxes_gen);
            boxes_checked_at = now_ms();
        }
        if let Some(boxes) = boxes.filter(|boxes| sent_boxes.as_ref() != Some(boxes)) {
            let frame = json!({ "type": CLOUD_BOXES_FRAME, "result": boxes.clone() });
            if outbound.try_send(frame).is_err() {
                return;
            }
            sent_boxes = Some(boxes);
        }
        if let Some(hit) = built {
            pending_external_rebuild = false;
            // If HUD enrichment transiently failed (`hud_degraded`), leave `built_stamp` empty so
            // the socket retries on the next check tick after `MIN_PUSH_GAP_MS`.
            built_stamp = (!hit.hud_degraded).then_some(hit.stamp);
            built_any_pooled_write_gen = hit.any_pooled_write_gen;
            built_db_stamp = Some(hit.db_stamp);
            built_origin_at = hit.origin_at;
            built_at = hit.at;
            let mut next = hit.summary;
            let mut position = hit.position;
            frame = match &sent {
                None => {
                    // A phone that came back gets what changed since the list it holds.
                    let since = resume
                        .take()
                        .and_then(|from| history(&state, shape).since(&from));
                    match since {
                        Some((mut patch, latest, at)) => {
                            patch.insert("type".into(), json!(RESUMED_FRAME));
                            patch.insert("seq".into(), json!(seq + 1));
                            next = latest;
                            position = Some(at);
                            Some(Value::Object(patch))
                        }
                        None => Some(summary_frame(seq + 1, &next)),
                    }
                }
                Some(previous) if Arc::ptr_eq(previous, &next) => None,
                Some(previous) => match list_patch(previous, &next) {
                    PatchOutcome::Unchanged => None,
                    PatchOutcome::Patch(mut patch) => {
                        patch.insert("type".into(), json!(PATCH_FRAME));
                        patch.insert("seq".into(), json!(seq + 1));
                        Some(Value::Object(patch))
                    }
                    PatchOutcome::Whole => Some(summary_frame(seq + 1, &next)),
                },
            };
            if let (Some(position), Some(Value::Object(frame))) = (position, frame.as_mut()) {
                frame.insert("position".into(), position.to_value());
            }
            if frame.is_some() {
                seq += 1;
                pushed_at = now_ms();
                sent = Some(next);
            }
        }
        if sent.is_none() {
            // Nothing to say until the first list is built; a read waits for the next tick.
            continue;
        }
        let quiet_too_long = now.saturating_sub(sent_at) >= ALIVE_MS;
        let frame = match frame {
            Some(frame) => Some(frame),
            None if request_id.is_some() || quiet_too_long => {
                Some(json!({ "type": ALIVE_FRAME, "seq": seq }))
            }
            None => None,
        };
        let Some(mut frame) = frame else { continue };
        if let (Some(id), Some(map)) = (request_id, frame.as_object_mut()) {
            if !id.is_null() {
                map.insert("requestId".into(), id);
            }
        }
        if outbound.try_send(frame).is_err() {
            return;
        }
        sent_at = now_ms();
    }
}

fn summary_frame(seq: u64, summary: &Map<String, Value>) -> Value {
    json!({ "type": SUMMARY_FRAME, "seq": seq, "summary": Value::Object(summary.clone()) })
}

#[derive(Debug, PartialEq)]
pub(crate) enum PatchOutcome {
    Unchanged,
    Patch(Map<String, Value>),
    /// The sessions cannot be keyed (a row without ids, or two rows with the same ids): send it whole.
    Whole,
}

/// A session's key on the wire: `[projectId, sessionId]`.
pub(super) type SessionKey = (String, String);

fn session_key(session: &Value) -> Option<SessionKey> {
    let project = session.get("projectId")?.as_str()?.to_string();
    let id = session.get("sessionId")?.as_str()?.to_string();
    Some((project, id))
}

/// The rows with their keys; `None` when one has no ids or two have the same.
pub(super) fn keyed(sessions: Option<&Value>) -> Option<Vec<(SessionKey, &Value)>> {
    let list = match sessions {
        None => return Some(Vec::new()),
        Some(Value::Array(list)) => list,
        Some(_) => return None,
    };
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::with_capacity(list.len());
    for session in list {
        let key = session_key(session)?;
        if !seen.insert(key.clone()) {
            return None;
        }
        out.push((key, session));
    }
    Some(out)
}

/// What changed from `previous` to `next`, ignoring `revision` (a new id on every build).
pub(crate) fn list_patch(previous: &Map<String, Value>, next: &Map<String, Value>) -> PatchOutcome {
    let (Some(old_sessions), Some(new_sessions)) =
        (keyed(previous.get("sessions")), keyed(next.get("sessions")))
    else {
        return PatchOutcome::Whole;
    };
    let mut patch = Map::new();
    let mut set = Map::new();
    for (key, value) in next {
        if key == "sessions" || key == "revision" {
            continue;
        }
        if previous.get(key) != Some(value) {
            set.insert(key.clone(), value.clone());
        }
    }
    let unset: Vec<Value> = previous
        .keys()
        .filter(|key| *key != "sessions" && *key != "revision" && !next.contains_key(*key))
        .map(|key| json!(key))
        .collect();
    let old_by_key: std::collections::HashMap<&(String, String), &Value> = old_sessions
        .iter()
        .map(|(key, value)| (key, *value))
        .collect();
    let new_keys: std::collections::HashSet<&(String, String)> =
        new_sessions.iter().map(|(key, _)| key).collect();
    let upsert: Vec<Value> = new_sessions
        .iter()
        .filter(|(key, value)| old_by_key.get(key) != Some(value))
        .map(|(_, value)| (*value).clone())
        .collect();
    let remove: Vec<Value> = old_sessions
        .iter()
        .filter(|(key, _)| !new_keys.contains(key))
        .map(|((project, id), _)| json!([project, id]))
        .collect();
    let old_order: Vec<&(String, String)> = old_sessions
        .iter()
        .map(|(key, _)| key)
        .filter(|key| new_keys.contains(key))
        .collect();
    let new_order: Vec<&(String, String)> = new_sessions.iter().map(|(key, _)| key).collect();
    // Added rows go where `order` says; without `order` the phone appends them, which is the
    // server's order only when every added row comes after the rows that stayed.
    let appended_in_place = {
        let kept: Vec<&(String, String)> = new_order
            .iter()
            .copied()
            .filter(|key| old_by_key.contains_key(key))
            .collect();
        kept == old_order && new_order.starts_with(&kept)
    };
    if !set.is_empty() {
        patch.insert("set".into(), Value::Object(set));
    }
    if !unset.is_empty() {
        patch.insert("unset".into(), Value::Array(unset));
    }
    if !upsert.is_empty() {
        patch.insert("upsert".into(), Value::Array(upsert));
    }
    if !remove.is_empty() {
        patch.insert("remove".into(), Value::Array(remove));
    }
    if !appended_in_place {
        let order = new_order
            .iter()
            .map(|(project, id)| json!([project, id]))
            .collect();
        patch.insert("order".into(), Value::Array(order));
    }
    if patch.is_empty() {
        PatchOutcome::Unchanged
    } else {
        PatchOutcome::Patch(patch)
    }
}
