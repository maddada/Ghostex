use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicI64, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;
use serde_json::{json, Map, Value};

use crate::constants::GXSERVER_PROTOCOL_VERSION;
use crate::delayed_sends::{
    insert_delayed_send_presentation_payload, insert_delayed_send_session_projection,
};
use crate::domain::{DomainRepository, DomainStateError};
use crate::events::EventPayload;

use super::*;

pub(crate) const PRESENTATION_SNAPSHOT_CACHE_TTL: Duration = Duration::from_secs(5);
const MAX_CACHED_SNAPSHOT_DATABASES: usize = 4;

type FileStamp = Option<(u128, u64)>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DbFileStamp {
    db: FileStamp,
    wal: FileStamp,
}

impl DbFileStamp {
    pub(crate) fn read(db_path: &str) -> Self {
        let stamp = |path: &Path| -> FileStamp {
            let meta = std::fs::metadata(path).ok()?;
            let modified = meta
                .modified()
                .ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |elapsed| elapsed.as_nanos());
            Some((modified, meta.len()))
        };
        let wal_path = format!("{db_path}-wal");
        Self {
            db: stamp(Path::new(db_path)),
            wal: stamp(Path::new(&wal_path)),
        }
    }
}

/// SQLite tables read (directly or transitively) by `read_presentation_snapshot`.
///
/// CDXC:StateSync 2026-12-27 WHY:
/// `PresentationSnapshotCacheKey` previously held `DbFileStamp` (mtime + size of `state.db` and
/// `state.db-wal`), so every unrelated WAL write (chat resources, message numbers, send ledgers,
/// message deliveries, session handovers, WAL checkpoints) invalidated the snapshot cache even
/// when nothing in `/api/readPresentationSnapshot` could have changed. Tracking pooled writes
/// strictly on these 15 presentation-relevant tables via SQLite's `update_hook` keeps the cache
/// warm across unrelated WAL writes while immediately invalidating even for non-broadcasting
/// writers to any snapshot input.
pub(crate) fn is_presentation_snapshot_table(table: &str) -> bool {
    matches!(
        table,
        "sessions"
            | "projects"
            | "metadata"
            | "notification_feed"
            | "delayed_sends"
            | "coordinators"
            | "coordinator_threads"
            | "coordinator_work_items"
            | "coordinator_remote_threads"
            | "lead_links"
            | "subworker_links"
            | "session_chat_queued_prompts"
            | "session_chat_drafts"
            | "session_agent_notes"
            | "stashed_prompts"
    )
}

/// Per-database SQLite write tracking for presentation snapshot caching.
///
/// Keyed by SQLite's resolved `db.path()` so pooled connections hold an `Arc` directly (zero
/// mutex locks or map lookups in `update_hook` / `release_marks`) and distinct databases never
/// interfere with one another.
pub(crate) struct PresentationDbWriteTrack {
    presentation_write_gen: AtomicU64,
    presentation_active_writers: AtomicUsize,
    global_sidebar_commands_write_gen: AtomicU64,
    global_sidebar_commands_active_writers: AtomicUsize,
    any_pooled_write_gen: AtomicU64,
    revision_write_gen: AtomicU64,
    // Per-table write generations for incremental presentation snapshot invalidation.
    sessions_write_gen: AtomicU64,
    projects_write_gen: AtomicU64,
    other_metadata_write_gen: AtomicU64,
    notification_feed_write_gen: AtomicU64,
    delayed_sends_write_gen: AtomicU64,
    coordinators_write_gen: AtomicU64,
    links_write_gen: AtomicU64,
    chat_sidecars_write_gen: AtomicU64,
    // Rowids of hot revision metadata rows whose UPDATEs are tracked separately from
    // `other_metadata_write_gen` (0 when unknown or deleted).
    presentation_rev_rowid: AtomicI64,
    session_fork_rev_rowid: AtomicI64,
    projects_rev_rowid: AtomicI64,
}

impl PresentationDbWriteTrack {
    fn new() -> Self {
        Self {
            presentation_write_gen: AtomicU64::new(1),
            presentation_active_writers: AtomicUsize::new(0),
            global_sidebar_commands_write_gen: AtomicU64::new(1),
            global_sidebar_commands_active_writers: AtomicUsize::new(0),
            any_pooled_write_gen: AtomicU64::new(1),
            revision_write_gen: AtomicU64::new(1),
            sessions_write_gen: AtomicU64::new(1),
            projects_write_gen: AtomicU64::new(1),
            other_metadata_write_gen: AtomicU64::new(1),
            notification_feed_write_gen: AtomicU64::new(1),
            delayed_sends_write_gen: AtomicU64::new(1),
            coordinators_write_gen: AtomicU64::new(1),
            links_write_gen: AtomicU64::new(1),
            chat_sidecars_write_gen: AtomicU64::new(1),
            presentation_rev_rowid: AtomicI64::new(0),
            session_fork_rev_rowid: AtomicI64::new(0),
            projects_rev_rowid: AtomicI64::new(0),
        }
    }

    pub(crate) fn note_any_pooled_write(&self) {
        self.any_pooled_write_gen.fetch_add(1, Ordering::AcqRel);
    }

    pub(crate) fn note_presentation_write_started(&self) {
        self.presentation_active_writers
            .fetch_add(1, Ordering::AcqRel);
        self.presentation_write_gen.fetch_add(1, Ordering::Release);
    }

    pub(crate) fn note_presentation_written(&self) {
        self.presentation_write_gen.fetch_add(1, Ordering::AcqRel);
    }

    pub(crate) fn note_presentation_table_write(
        &self,
        action: rusqlite::hooks::Action,
        table: &str,
        rowid: i64,
    ) {
        match table {
            "sessions" => {
                self.sessions_write_gen.fetch_add(1, Ordering::Release);
            }
            "projects" => {
                self.projects_write_gen.fetch_add(1, Ordering::Release);
            }
            "metadata" => {
                if action == rusqlite::hooks::Action::SQLITE_UPDATE && rowid > 0 {
                    if rowid == self.presentation_rev_rowid.load(Ordering::Acquire)
                        || rowid == self.session_fork_rev_rowid.load(Ordering::Acquire)
                        || rowid == self.projects_rev_rowid.load(Ordering::Acquire)
                    {
                        return;
                    }
                } else if action == rusqlite::hooks::Action::SQLITE_DELETE && rowid > 0 {
                    let _ = self.presentation_rev_rowid.compare_exchange(
                        rowid,
                        0,
                        Ordering::AcqRel,
                        Ordering::Acquire,
                    );
                    let _ = self.session_fork_rev_rowid.compare_exchange(
                        rowid,
                        0,
                        Ordering::AcqRel,
                        Ordering::Acquire,
                    );
                    let _ = self.projects_rev_rowid.compare_exchange(
                        rowid,
                        0,
                        Ordering::AcqRel,
                        Ordering::Acquire,
                    );
                }
                self.other_metadata_write_gen
                    .fetch_add(1, Ordering::Release);
            }
            "notification_feed" => {
                self.notification_feed_write_gen
                    .fetch_add(1, Ordering::Release);
            }
            "delayed_sends" => {
                self.delayed_sends_write_gen.fetch_add(1, Ordering::Release);
            }
            "coordinators"
            | "coordinator_threads"
            | "coordinator_work_items"
            | "coordinator_remote_threads" => {
                self.coordinators_write_gen.fetch_add(1, Ordering::Release);
            }
            "lead_links" | "subworker_links" => {
                self.links_write_gen.fetch_add(1, Ordering::Release);
            }
            "session_chat_queued_prompts"
            | "session_chat_drafts"
            | "session_agent_notes"
            | "stashed_prompts" => {
                self.chat_sidecars_write_gen.fetch_add(1, Ordering::Release);
            }
            _ => {
                self.other_metadata_write_gen
                    .fetch_add(1, Ordering::Release);
            }
        }
    }

    pub(crate) fn remember_known_metadata_rowids(&self, db: &Connection) {
        let Ok(mut stmt) = db.prepare_cached(
            "SELECT key, rowid FROM metadata \
             WHERE key IN ('presentationRevision', 'sessionForkRevision', 'projectsRevision')",
        ) else {
            return;
        };
        let Ok(rows) = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        }) else {
            return;
        };
        for row in rows.flatten() {
            match row.0.as_str() {
                "presentationRevision" => {
                    self.presentation_rev_rowid.store(row.1, Ordering::Release);
                }
                "sessionForkRevision" => {
                    self.session_fork_rev_rowid.store(row.1, Ordering::Release);
                }
                "projectsRevision" => {
                    self.projects_rev_rowid.store(row.1, Ordering::Release);
                }
                _ => {}
            }
        }
    }

    pub(crate) fn remember_presentation_rev_rowid_if_unset(&self, db: &Connection) {
        if self.presentation_rev_rowid.load(Ordering::Acquire) == 0 {
            self.remember_known_metadata_rowids(db);
        }
    }

    pub(crate) fn reset_for_vacuum(&self) {
        self.presentation_rev_rowid.store(0, Ordering::Release);
        self.session_fork_rev_rowid.store(0, Ordering::Release);
        self.projects_rev_rowid.store(0, Ordering::Release);
        self.sessions_write_gen.fetch_add(1, Ordering::Release);
        self.projects_write_gen.fetch_add(1, Ordering::Release);
        self.other_metadata_write_gen
            .fetch_add(1, Ordering::Release);
        self.notification_feed_write_gen
            .fetch_add(1, Ordering::Release);
        self.delayed_sends_write_gen.fetch_add(1, Ordering::Release);
        self.coordinators_write_gen.fetch_add(1, Ordering::Release);
        self.links_write_gen.fetch_add(1, Ordering::Release);
        self.chat_sidecars_write_gen.fetch_add(1, Ordering::Release);
    }

    pub(crate) fn table_gens(&self) -> PresentationTableGens {
        PresentationTableGens {
            sessions: self.sessions_write_gen.load(Ordering::Acquire),
            projects: self.projects_write_gen.load(Ordering::Acquire),
            other_metadata: self.other_metadata_write_gen.load(Ordering::Acquire),
            notification_feed: self.notification_feed_write_gen.load(Ordering::Acquire),
            delayed_sends: self.delayed_sends_write_gen.load(Ordering::Acquire),
            coordinators: self.coordinators_write_gen.load(Ordering::Acquire),
            links: self.links_write_gen.load(Ordering::Acquire),
            chat_sidecars: self.chat_sidecars_write_gen.load(Ordering::Acquire),
        }
    }

    /// Captures `(presentation_write_gen, any_pooled_write_gen, table_gens)` atomically with
    /// respect to active presentation writers, returning `None` if any writer is active or ran
    /// between the before and after checks.
    pub(crate) fn snapshot_stable_gens(&self) -> Option<(u64, u64, PresentationTableGens)> {
        if self.active_writers() != 0 {
            return None;
        }
        let presentation_db_write_gen = self.presentation_write_gen();
        let any_pooled_write_gen = self.any_pooled_write_gen();
        let table_gens = self.table_gens();
        if self.active_writers() != 0 || self.presentation_write_gen() != presentation_db_write_gen
        {
            return None;
        }
        Some((presentation_db_write_gen, any_pooled_write_gen, table_gens))
    }

    pub(crate) fn note_presentation_write_finished(&self) {
        self.presentation_write_gen.fetch_add(1, Ordering::Release);
        self.presentation_active_writers
            .fetch_sub(1, Ordering::AcqRel);
    }

    pub(crate) fn note_global_sidebar_commands_write_started(&self) {
        self.global_sidebar_commands_active_writers
            .fetch_add(1, Ordering::AcqRel);
        self.global_sidebar_commands_write_gen
            .fetch_add(1, Ordering::Release);
    }

    pub(crate) fn note_global_sidebar_commands_written(&self) {
        self.global_sidebar_commands_write_gen
            .fetch_add(1, Ordering::AcqRel);
    }

    pub(crate) fn note_global_sidebar_commands_write_finished(&self) {
        self.global_sidebar_commands_write_gen
            .fetch_add(1, Ordering::Release);
        self.global_sidebar_commands_active_writers
            .fetch_sub(1, Ordering::AcqRel);
    }

    pub(crate) fn presentation_write_gen(&self) -> u64 {
        self.presentation_write_gen.load(Ordering::Acquire)
    }

    pub(crate) fn active_writers(&self) -> usize {
        self.presentation_active_writers.load(Ordering::Acquire)
    }

    pub(crate) fn global_sidebar_commands_write_gen(&self) -> u64 {
        self.global_sidebar_commands_write_gen
            .load(Ordering::Acquire)
    }

    pub(crate) fn global_sidebar_commands_active_writers(&self) -> usize {
        self.global_sidebar_commands_active_writers
            .load(Ordering::Acquire)
    }

    pub(crate) fn any_pooled_write_gen(&self) -> u64 {
        self.any_pooled_write_gen.load(Ordering::Acquire)
    }

    /// Moves with every presentation revision this process wrote to this database.
    /// `presentation_revision_write_generation` moves with every database's.
    pub(crate) fn revision_write_gen(&self) -> u64 {
        self.revision_write_gen.load(Ordering::Acquire)
    }
}

pub(crate) fn presentation_db_write_track(db_path: &str) -> Arc<PresentationDbWriteTrack> {
    static TRACKS: OnceLock<Mutex<HashMap<String, Arc<PresentationDbWriteTrack>>>> =
        OnceLock::new();
    let mut tracks = TRACKS
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    Arc::clone(
        tracks
            .entry(db_path.to_string())
            .or_insert_with(|| Arc::new(PresentationDbWriteTrack::new())),
    )
}

/// RAII guard for whole-database maintenance (`VACUUM`) on a `state.db` file: keeps
/// `presentation_active_writers` non-zero until dropped strictly after maintenance finishes.
pub(crate) struct PresentationSnapshotDbWriteGuard {
    track: Option<Arc<PresentationDbWriteTrack>>,
    db_path: Option<String>,
}

impl PresentationSnapshotDbWriteGuard {
    pub(crate) fn new(db: &Connection) -> Self {
        let db_path = db
            .path()
            .filter(|path| !path.is_empty())
            .map(str::to_string);
        let track = db_path.as_deref().map(presentation_db_write_track);
        if let Some(track) = track.as_ref() {
            track.note_any_pooled_write();
            track.note_presentation_write_started();
            track.reset_for_vacuum();
        }
        if let Some(path) = db_path.as_deref() {
            evict_incremental_snapshot_base(path);
        }
        Self { track, db_path }
    }
}

impl Drop for PresentationSnapshotDbWriteGuard {
    fn drop(&mut self) {
        if let Some(path) = self.db_path.as_deref() {
            evict_incremental_snapshot_base(path);
        }
        if let Some(track) = self.track.as_ref() {
            track.reset_for_vacuum();
            track.note_presentation_write_finished();
            track.note_any_pooled_write();
        }
    }
}

/// Non-SQLite / in-memory overlays read during `read_presentation_snapshot` whose writers may not
/// broadcast a presentation event or write a tracked SQLite table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PresentationSnapshotOverlays {
    coordinator_live_gen: u64,
    thread_screen_waits_gen: u64,
    stuck_sessions_gen: u64,
    pending_switch_gen: u64,
    host_mode_switching_gen: u64,
    gave_up_gen: u64,
    close_after_done_deadlines_gen: u64,
    presented_bots_gen: u64,
    owner_asks_gen: u64,
    secret_requests_gen: u64,
    autopilot_gen: u64,
    dismissed_cards_gen: u64,
    mutes_gen: u64,
    connector_cards_gen: u64,
    media_cards_gen: u64,
    gbots_shown: bool,
    gx_air_enabled: bool,
    worker_alerts: crate::worker_alerts::WorkerAlerts,
}

impl PresentationSnapshotOverlays {
    pub(crate) fn read() -> Self {
        Self {
            coordinator_live_gen: crate::coordinators::live_generation(),
            thread_screen_waits_gen: crate::coordinators::thread_screen_waits_generation(),
            stuck_sessions_gen: crate::coordinators::stuck_sessions_generation(),
            pending_switch_gen: crate::acp::pending_switch::generation(),
            host_mode_switching_gen: crate::acp::host_mode_switching::changes(),
            gave_up_gen: crate::session_self_heal::gave_up_generation(),
            close_after_done_deadlines_gen: crate::close_after_done::deadlines_generation(),
            presented_bots_gen: crate::gbots::presented_bots_generation(),
            owner_asks_gen: crate::owner_asks::generation(),
            secret_requests_gen: crate::secret_requests::generation(),
            autopilot_gen: crate::autopilot::presentation_generation(),
            dismissed_cards_gen: crate::coordinators::dismissed_cards_generation(),
            mutes_gen: crate::inbox_list::mutes_generation(),
            connector_cards_gen: crate::connectors::waiting_connector_cards_generation(),
            media_cards_gen: crate::media::waiting_media_cards_generation(),
            gbots_shown: crate::gbots::gbots_shown(),
            gx_air_enabled: crate::coordinators::gx_air_on(),
            worker_alerts: crate::worker_alerts::worker_alerts(),
        }
    }

    pub(crate) fn presented_bots_gen(&self) -> u64 {
        self.presented_bots_gen
    }

    pub(crate) fn gbots_shown(&self) -> bool {
        self.gbots_shown
    }

    pub(crate) fn autopilot_gen(&self) -> u64 {
        self.autopilot_gen
    }

    pub(crate) fn mutes_gen(&self) -> u64 {
        self.mutes_gen
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PresentationSnapshotCacheKey {
    db_path: String,
    server_id: String,
    revision: i64,
    auto_settle_bits: Option<u64>,
    sidebar_v2_selected: bool,
    sidebar_spaces_enabled: bool,
    workspaces_enabled: bool,
    presentation_db_write_gen: u64,
    table_gens: PresentationTableGens,
    overlays: PresentationSnapshotOverlays,
    project_caches_gen: ProjectCachesGen,
    session_caches_gen: SessionCachesGen,
    presentation_changes: u64,
}

impl PresentationSnapshotCacheKey {
    pub(crate) fn db_path(&self) -> &str {
        &self.db_path
    }

    pub(crate) fn workspaces_enabled(&self) -> bool {
        self.workspaces_enabled
    }

    pub(crate) fn table_gens(&self) -> PresentationTableGens {
        self.table_gens
    }

    pub(crate) fn overlays_copy(&self) -> PresentationSnapshotOverlays {
        self.overlays
    }

    #[cfg(test)]
    pub(crate) fn presentation_db_write_gen(&self) -> u64 {
        self.presentation_db_write_gen
    }

    #[cfg(test)]
    pub(crate) fn overlays(&self) -> PresentationSnapshotOverlays {
        self.overlays
    }
}

#[cfg(test)]
static SNAPSHOT_CACHE_FIFO_EVICTIONS: AtomicU64 = AtomicU64::new(0);

#[cfg(test)]
pub(crate) fn snapshot_cache_fifo_evictions() -> u64 {
    SNAPSHOT_CACHE_FIFO_EVICTIONS.load(Ordering::Acquire)
}

pub(crate) struct CachedPresentationSnapshot {
    parts: Option<Arc<SnapshotParts>>,
    snapshot: OnceLock<Arc<Value>>,
    revision: i64,
    icon_refs_snapshot: OnceLock<Arc<Value>>,
    icon_refs_http_snapshot: OnceLock<Arc<Value>>,
    ws_event_legacy: OnceLock<EventPayload>,
    ws_event_icon_refs: OnceLock<EventPayload>,
}

impl CachedPresentationSnapshot {
    pub(crate) fn new(snapshot: Value) -> Self {
        let revision = snapshot
            .get("revision")
            .and_then(Value::as_i64)
            .unwrap_or(1);
        let cell = OnceLock::new();
        let _ = cell.set(Arc::new(snapshot));
        Self {
            parts: None,
            snapshot: cell,
            revision,
            icon_refs_snapshot: OnceLock::new(),
            icon_refs_http_snapshot: OnceLock::new(),
            ws_event_legacy: OnceLock::new(),
            ws_event_icon_refs: OnceLock::new(),
        }
    }

    pub(crate) fn from_parts(parts: Arc<SnapshotParts>) -> Self {
        let revision = parts.revision;
        Self {
            parts: Some(parts),
            snapshot: OnceLock::new(),
            revision,
            icon_refs_snapshot: OnceLock::new(),
            icon_refs_http_snapshot: OnceLock::new(),
            ws_event_legacy: OnceLock::new(),
            ws_event_icon_refs: OnceLock::new(),
        }
    }

    pub(crate) fn snapshot(&self, icon_refs: bool) -> Arc<Value> {
        if !icon_refs {
            return Arc::clone(self.snapshot.get_or_init(|| {
                let parts = self
                    .parts
                    .as_ref()
                    .expect("CachedPresentationSnapshot has either parts or snapshot");
                Arc::new(parts.to_value(IconViewMode::Inline))
            }));
        }
        Arc::clone(self.icon_refs_snapshot.get_or_init(|| {
            if let Some(parts) = self.parts.as_ref() {
                Arc::new(parts.to_value(IconViewMode::RefsWithMap))
            } else {
                Arc::new(crate::server::deduplicate_snapshot_icons(
                    self.snapshot.get().expect("snapshot initialized"),
                ))
            }
        }))
    }

    /// HTTP `/api/readPresentationSnapshot` view when `"iconRefs": true`: swaps
    /// `discoveredIconDataUrl -> discoveredIconRef` and omits `iconsByRef` (only WS
    /// `PresentationSnapshot` reads `iconsByRef`), served zero-clone for `!slim && iconRefs`.
    pub(crate) fn http_icon_refs_snapshot(&self) -> Arc<Value> {
        Arc::clone(self.icon_refs_http_snapshot.get_or_init(|| {
            if let Some(parts) = self.parts.as_ref() {
                Arc::new(parts.to_value(IconViewMode::RefsOnly))
            } else {
                Arc::new(crate::server::strip_snapshot_icons_to_refs(
                    self.snapshot.get().expect("snapshot initialized"),
                ))
            }
        }))
    }

    /// Zero-clone streaming HTTP serialization view when backed by `SnapshotParts`.
    pub(crate) fn http_view(
        &self,
        slim: bool,
        icon_mode: IconViewMode,
    ) -> Option<SnapshotPartsView> {
        self.parts
            .as_ref()
            .map(|parts| SnapshotPartsView::new(Arc::clone(parts), slim, icon_mode))
    }

    /// Zero-clone filtered streaming HTTP serialization view for `onlySessions` (`!sessionsOnly`).
    pub(crate) fn try_filtered_http_view(
        &self,
        keys: &[(String, String)],
        slim: bool,
        icon_mode: IconViewMode,
    ) -> Option<FilteredSnapshotPartsView> {
        let parts = self.parts.as_ref()?;
        FilteredSnapshotPartsView::try_new(Arc::clone(parts), keys, slim, icon_mode)
    }

    /// Evaluates `predicate` across every `(projectId, sessionId)` in this snapshot without
    /// materializing a monolithic `Arc<Value>` when backed by `SnapshotParts`.
    pub(crate) fn all_session_keys(&self, mut predicate: impl FnMut(&str, &str) -> bool) -> bool {
        if let Some(parts) = self.parts.as_ref() {
            return parts.session_keys().all(|(pid, sid)| predicate(pid, sid));
        }
        let snapshot = self.snapshot(false);
        let Some(sessions) = snapshot.get("sessions").and_then(Value::as_array) else {
            return false;
        };
        sessions.iter().all(|session| {
            let (Some(pid), Some(sid)) = (
                session.get("projectId").and_then(Value::as_str),
                session.get("sessionId").and_then(Value::as_str),
            ) else {
                return false;
            };
            predicate(pid, sid)
        })
    }

    pub(crate) fn revision(&self) -> i64 {
        self.revision
    }

    pub(crate) fn ws_event(
        &self,
        server_id: &str,
        client_id: Option<&str>,
        icon_refs: bool,
    ) -> EventPayload {
        if let Some(client_id) = client_id {
            return self.build_ws_event(server_id, Some(client_id), icon_refs);
        }
        let slot = if icon_refs {
            &self.ws_event_icon_refs
        } else {
            &self.ws_event_legacy
        };
        slot.get_or_init(|| self.build_ws_event(server_id, None, icon_refs))
            .clone()
    }

    fn build_ws_event(
        &self,
        server_id: &str,
        client_id: Option<&str>,
        icon_refs: bool,
    ) -> EventPayload {
        if let Some(parts) = self.parts.as_ref() {
            return build_presentation_snapshot_ws_event_from_parts(
                server_id,
                client_id,
                self.revision,
                Arc::clone(parts),
                icon_refs,
            );
        }
        build_presentation_snapshot_ws_event(
            server_id,
            client_id,
            self.revision,
            (*self.snapshot(icon_refs)).clone(),
        )
    }
}

fn build_presentation_snapshot_ws_event_from_parts(
    server_id: &str,
    client_id: Option<&str>,
    revision: i64,
    parts: Arc<SnapshotParts>,
    icon_refs: bool,
) -> EventPayload {
    #[derive(Serialize)]
    struct WsPresentationSnapshotWire<'a> {
        #[serde(rename = "clientId", skip_serializing_if = "Option::is_none")]
        client_id: Option<&'a str>,
        #[serde(rename = "protocolVersion")]
        protocol_version: serde_json::Number,
        revision: i64,
        #[serde(rename = "serverId")]
        server_id: &'a str,
        snapshot: SnapshotPartsView,
        #[serde(rename = "type")]
        event_type: &'static str,
    }
    let icon_mode = if icon_refs {
        IconViewMode::RefsWithMap
    } else {
        IconViewMode::Inline
    };
    let wire = WsPresentationSnapshotWire {
        client_id,
        protocol_version: serde_json::Number::from(GXSERVER_PROTOCOL_VERSION),
        revision,
        server_id,
        snapshot: SnapshotPartsView::new(parts, false, icon_mode),
        event_type: "presentationSnapshot",
    };
    let mut text =
        serde_json::to_string(&wire).expect("serialize presentationSnapshot ws event from parts");
    text.push('\n');
    let mut envelope = Map::new();
    if let Some(client_id) = client_id {
        envelope.insert("clientId".to_string(), Value::String(client_id.to_string()));
    }
    envelope.insert(
        "protocolVersion".to_string(),
        Value::Number(serde_json::Number::from(GXSERVER_PROTOCOL_VERSION)),
    );
    envelope.insert(
        "revision".to_string(),
        Value::Number(serde_json::Number::from(revision)),
    );
    envelope.insert("serverId".to_string(), Value::String(server_id.to_string()));
    envelope.insert(
        "type".to_string(),
        Value::String("presentationSnapshot".to_string()),
    );
    EventPayload::from_preencoded_text(Value::Object(envelope), text.into())
}

fn build_presentation_snapshot_ws_event(
    server_id: &str,
    client_id: Option<&str>,
    revision: i64,
    snapshot: Value,
) -> EventPayload {
    let mut event = Map::new();
    if let Some(client_id) = client_id {
        event.insert("clientId".to_string(), Value::String(client_id.to_string()));
    }
    event.insert(
        "protocolVersion".to_string(),
        Value::Number(serde_json::Number::from(GXSERVER_PROTOCOL_VERSION)),
    );
    event.insert(
        "revision".to_string(),
        Value::Number(serde_json::Number::from(revision)),
    );
    event.insert("serverId".to_string(), Value::String(server_id.to_string()));
    event.insert("snapshot".to_string(), snapshot);
    event.insert(
        "type".to_string(),
        Value::String("presentationSnapshot".to_string()),
    );
    EventPayload::from(Value::Object(event))
}

struct SnapshotCacheEntry {
    key: PresentationSnapshotCacheKey,
    /// The `SnapshotBuildTurn` that built it.
    build: u64,
    /// `any_pooled_write_gen` captured before `db_stamp` when this entry was built. While
    /// unchanged, a `db_stamp` mismatch proves an unpooled or external SQLite writer modified
    /// `state.db`, invalidating the cache immediately without coupling it to unrelated pooled WAL
    /// writes.
    any_pooled_write_gen: u64,
    db_stamp: DbFileStamp,
    cached_at: Instant,
    entry: Arc<CachedPresentationSnapshot>,
}

#[derive(Default)]
struct SnapshotCache {
    entries: VecDeque<SnapshotCacheEntry>,
    incremental_bases: VecDeque<IncrementalSnapshotBase>,
    expiry_scheduled: bool,
}

fn snapshot_cache() -> &'static Mutex<SnapshotCache> {
    static CACHE: OnceLock<Mutex<SnapshotCache>> = OnceLock::new();
    CACHE.get_or_init(Mutex::default)
}

fn drain_expired_entries(
    entries: &mut VecDeque<SnapshotCacheEntry>,
    now: Instant,
) -> Vec<SnapshotCacheEntry> {
    let mut expired = Vec::new();
    let mut kept = VecDeque::with_capacity(entries.len());
    for item in entries.drain(..) {
        if now.duration_since(item.cached_at) < PRESENTATION_SNAPSHOT_CACHE_TTL {
            kept.push_back(item);
        } else {
            expired.push(item);
        }
    }
    *entries = kept;
    expired
}

fn drain_expired_bases(
    bases: &mut VecDeque<IncrementalSnapshotBase>,
    now: Instant,
) -> Vec<IncrementalSnapshotBase> {
    let mut expired = Vec::new();
    let mut kept = VecDeque::with_capacity(bases.len());
    for item in bases.drain(..) {
        if now.duration_since(item.last_used_at) < INCREMENTAL_BASE_IDLE_TTL {
            kept.push_back(item);
        } else {
            expired.push(item);
        }
    }
    *bases = kept;
    expired
}

pub(crate) fn take_incremental_snapshot_base(db_path: &str) -> Option<IncrementalSnapshotBase> {
    let (found, expired) = {
        let mut cache = snapshot_cache().lock().ok()?;
        let now = Instant::now();
        let expired = drain_expired_bases(&mut cache.incremental_bases, now);
        let pos = cache
            .incremental_bases
            .iter()
            .position(|base| base.db_path == db_path);
        let found = pos.and_then(|idx| cache.incremental_bases.remove(idx));
        (found, expired)
    };
    drop(expired);
    found
}

pub(crate) fn evict_incremental_snapshot_base(db_path: &str) {
    let mut evicted = Vec::new();
    if let Ok(mut cache) = snapshot_cache().lock() {
        let mut kept = VecDeque::with_capacity(cache.incremental_bases.len());
        for base in cache.incremental_bases.drain(..) {
            if base.db_path == db_path {
                evicted.push(base);
            } else {
                kept.push_back(base);
            }
        }
        cache.incremental_bases = kept;
    }
    drop(evicted);
}

pub(crate) fn presentation_snapshot_cache_key(
    db: &Connection,
    server_id: &str,
    revision: i64,
    auto_settle_after_days: Option<f64>,
    sidebar_v2_selected: bool,
    sidebar_spaces_enabled: bool,
    presentation_changes: u64,
) -> (Option<PresentationSnapshotCacheKey>, u64) {
    let Some(db_path) = db.path().filter(|path| !path.is_empty()) else {
        return (None, 0);
    };
    if crate::storage::kept_rows::view(db) != Some(crate::storage::kept_rows::View::Latest) {
        return (None, 0);
    }
    let track = presentation_db_write_track(db_path);
    let Some((presentation_db_write_gen, any_pooled_write_gen, table_gens)) =
        track.snapshot_stable_gens()
    else {
        return (None, 0);
    };
    let overlays = PresentationSnapshotOverlays::read();
    let workspaces_enabled = crate::workspaces::workspaces_feature_enabled();
    let project_caches_gen = ProjectCachesGen::read(&overlays, workspaces_enabled);
    let session_caches_gen = SessionCachesGen::read(overlays, workspaces_enabled);
    (
        Some(PresentationSnapshotCacheKey {
            db_path: db_path.to_string(),
            server_id: server_id.to_string(),
            revision,
            auto_settle_bits: auto_settle_after_days.map(f64::to_bits),
            sidebar_v2_selected,
            sidebar_spaces_enabled,
            workspaces_enabled,
            presentation_db_write_gen,
            table_gens,
            overlays,
            project_caches_gen,
            session_caches_gen,
            presentation_changes,
        }),
        any_pooled_write_gen,
    )
}

pub(crate) fn get_cached_presentation_snapshot(
    key: &PresentationSnapshotCacheKey,
    any_pooled_write_gen: u64,
) -> Option<Arc<CachedPresentationSnapshot>> {
    let (candidate, expired) = {
        let mut cache = snapshot_cache().lock().ok()?;
        let now = Instant::now();
        let expired = drain_expired_entries(&mut cache.entries, now);
        let candidate = cache.entries.iter().find_map(|item| {
            if item.key == *key {
                let verify_external_stamp = (item.any_pooled_write_gen == any_pooled_write_gen)
                    .then(|| item.db_stamp.clone());
                Some((Arc::clone(&item.entry), verify_external_stamp, item.build))
            } else {
                None
            }
        });
        (candidate, expired)
    };
    drop(expired);
    let (entry, verify_external_stamp, build) = candidate?;
    if let Some(expected_stamp) = verify_external_stamp {
        if DbFileStamp::read(&key.db_path) != expected_stamp {
            evict_cached_presentation_snapshot(&key.db_path, build);
            evict_incremental_snapshot_base(&key.db_path);
            return None;
        }
    }
    Some(entry)
}

fn evict_cached_presentation_snapshot(db_path: &str, build: u64) {
    let mut evicted = Vec::new();
    if let Ok(mut cache) = snapshot_cache().lock() {
        let mut kept = VecDeque::with_capacity(cache.entries.len());
        for item in cache.entries.drain(..) {
            if item.key.db_path == db_path && item.build == build {
                evicted.push(item);
            } else {
                kept.push_back(item);
            }
        }
        cache.entries = kept;
    }
    drop(evicted);
}

#[derive(Default)]
struct SnapshotBuilds {
    started: u64,
    running: bool,
}

fn snapshot_builds() -> &'static (Mutex<SnapshotBuilds>, Condvar) {
    static BUILDS: OnceLock<(Mutex<SnapshotBuilds>, Condvar)> = OnceLock::new();
    BUILDS.get_or_init(Default::default)
}

/// The right to build the full snapshot, held by one caller at a time and given back on drop.
pub(crate) struct SnapshotBuildTurn {
    build: u64,
}

impl Drop for SnapshotBuildTurn {
    fn drop(&mut self) {
        let (builds, finished) = snapshot_builds();
        builds
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .running = false;
        finished.notify_all();
    }
}

pub(crate) enum SnapshotBuild {
    Mine(SnapshotBuildTurn),
    Shared(Arc<CachedPresentationSnapshot>),
}

/// CDXC:StateSync 2026-12-26 WHY:
/// Any write to the database changes the cache key, so with many agents at work nearly every
/// reader missed the cache and built the whole list itself, one after another. A reader may share
/// a list whose build started after it asked: that build saw everything the reader could have
/// expected to see, its own writes included. So a burst of readers costs at most two builds,
/// and nobody gets an older list than if they had built it themselves.
///
/// The builder must not take the presentation event sequencer: subscribers wait here holding it.
pub(crate) fn join_presentation_snapshot_build(db_path: &str, server_id: &str) -> SnapshotBuild {
    let (builds, finished) = snapshot_builds();
    let mut state = builds
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let asked_after = state.started;
    loop {
        if state.started > asked_after {
            if let Some(shared) = snapshot_built_after(db_path, server_id, asked_after) {
                return SnapshotBuild::Shared(shared);
            }
        }
        if !state.running {
            state.running = true;
            state.started += 1;
            return SnapshotBuild::Mine(SnapshotBuildTurn {
                build: state.started,
            });
        }
        state = finished
            .wait(state)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
    }
}

fn snapshot_built_after(
    db_path: &str,
    server_id: &str,
    asked_after: u64,
) -> Option<Arc<CachedPresentationSnapshot>> {
    let cache = snapshot_cache().lock().ok()?;
    cache
        .entries
        .iter()
        .find(|item| {
            item.build > asked_after
                && item.key.db_path == db_path
                && item.key.server_id == server_id
        })
        .map(|item| Arc::clone(&item.entry))
}

pub(crate) fn put_cached_presentation_snapshot_parts(
    turn: &SnapshotBuildTurn,
    key: PresentationSnapshotCacheKey,
    any_pooled_write_gen: u64,
    db_stamp: DbFileStamp,
    parts: Arc<SnapshotParts>,
    next_base: Option<IncrementalSnapshotBase>,
) -> Arc<CachedPresentationSnapshot> {
    let entry = Arc::new(CachedPresentationSnapshot::from_parts(parts));
    put_cached_presentation_snapshot_entry(
        turn,
        key,
        any_pooled_write_gen,
        db_stamp,
        entry,
        next_base,
    )
}

#[cfg(test)]
#[allow(dead_code)]
pub(crate) fn put_cached_presentation_snapshot(
    turn: &SnapshotBuildTurn,
    key: PresentationSnapshotCacheKey,
    any_pooled_write_gen: u64,
    db_stamp: DbFileStamp,
    snapshot: Value,
) -> Arc<CachedPresentationSnapshot> {
    let entry = Arc::new(CachedPresentationSnapshot::new(snapshot));
    put_cached_presentation_snapshot_entry(turn, key, any_pooled_write_gen, db_stamp, entry, None)
}

fn put_cached_presentation_snapshot_entry(
    turn: &SnapshotBuildTurn,
    key: PresentationSnapshotCacheKey,
    any_pooled_write_gen: u64,
    db_stamp: DbFileStamp,
    entry: Arc<CachedPresentationSnapshot>,
    next_base: Option<IncrementalSnapshotBase>,
) -> Arc<CachedPresentationSnapshot> {
    let mut evicted = Vec::new();
    let mut evicted_bases = Vec::new();
    let spawn_runtime = if let Ok(mut cache) = snapshot_cache().lock() {
        let now = Instant::now();
        evicted.extend(drain_expired_entries(&mut cache.entries, now));
        evicted_bases.extend(drain_expired_bases(&mut cache.incremental_bases, now));
        let mut kept = VecDeque::with_capacity(cache.entries.len());
        for item in cache.entries.drain(..) {
            if item.key.db_path == key.db_path {
                evicted.push(item);
            } else {
                kept.push_back(item);
            }
        }
        cache.entries = kept;
        while cache.entries.len() >= MAX_CACHED_SNAPSHOT_DATABASES {
            if let Some(oldest) = cache.entries.pop_front() {
                #[cfg(test)]
                SNAPSHOT_CACHE_FIFO_EVICTIONS.fetch_add(1, Ordering::AcqRel);
                evicted.push(oldest);
            }
        }
        cache.entries.push_back(SnapshotCacheEntry {
            key,
            build: turn.build,
            any_pooled_write_gen,
            db_stamp,
            cached_at: now,
            entry: Arc::clone(&entry),
        });
        if let Some(base) = next_base {
            let mut kept_bases = VecDeque::with_capacity(cache.incremental_bases.len() + 1);
            for existing in cache.incremental_bases.drain(..) {
                if existing.db_path == base.db_path {
                    evicted_bases.push(existing);
                } else {
                    kept_bases.push_back(existing);
                }
            }
            cache.incremental_bases = kept_bases;
            while cache.incremental_bases.len() >= MAX_CACHED_SNAPSHOT_DATABASES {
                if let Some(oldest) = cache.incremental_bases.pop_front() {
                    evicted_bases.push(oldest);
                }
            }
            cache.incremental_bases.push_back(base);
        }
        if !cache.expiry_scheduled {
            if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                cache.expiry_scheduled = true;
                Some(runtime)
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    };
    drop(evicted);
    drop(evicted_bases);
    // Reap expired cached snapshots and idle incremental bases automatically so an idle daemon
    // does not keep snapshot trees pinned forever.
    if let Some(runtime) = spawn_runtime {
        runtime.spawn(async move {
            loop {
                let (next_deadline, expired, expired_bases) = {
                    let Ok(mut cache) = snapshot_cache().lock() else {
                        return;
                    };
                    let now = Instant::now();
                    let expired = drain_expired_entries(&mut cache.entries, now);
                    let expired_bases = drain_expired_bases(&mut cache.incremental_bases, now);
                    let earliest_entry = cache
                        .entries
                        .iter()
                        .map(|item| item.cached_at + PRESENTATION_SNAPSHOT_CACHE_TTL)
                        .min();
                    let earliest_base = cache
                        .incremental_bases
                        .iter()
                        .map(|base| base.last_used_at + INCREMENTAL_BASE_IDLE_TTL)
                        .min();
                    let earliest = match (earliest_entry, earliest_base) {
                        (Some(a), Some(b)) => Some(a.min(b)),
                        (Some(a), None) => Some(a),
                        (None, Some(b)) => Some(b),
                        (None, None) => None,
                    };
                    if earliest.is_none() {
                        cache.expiry_scheduled = false;
                    }
                    (earliest, expired, expired_bases)
                };
                drop(expired);
                drop(expired_bases);
                let Some(deadline) = next_deadline else {
                    return;
                };
                tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)).await;
            }
        });
    }
    entry
}

pub(crate) fn invalidate_presentation_snapshot_cache(db: &Connection) {
    let Some(db_path) = db.path().filter(|path| !path.is_empty()) else {
        return;
    };
    let mut evicted = Vec::new();
    if let Ok(mut cache) = snapshot_cache().lock() {
        let mut kept = VecDeque::with_capacity(cache.entries.len());
        for item in cache.entries.drain(..) {
            if item.key.db_path == db_path {
                evicted.push(item);
            } else {
                kept.push_back(item);
            }
        }
        cache.entries = kept;
    }
    drop(evicted);
}

/*
CDXC:StateSync 2026-09-01:
The snapshot is projected from a session list its callers have ALREADY read for
their sync passes, so it takes that list instead of paying for a second full
hydration of the registry. A caller whose sync passes actually wrote rows
re-lists first and hands the fresh list here, which is the same freshness rule
`/api/listSessions` follows.
*/
pub fn read_presentation_snapshot(
    db: &Connection,
    server_id: &str,
    auto_settle_after_days: Option<f64>,
    sidebar_v2_selected: bool,
    sidebar_spaces_enabled: bool,
    sessions: Vec<Value>,
) -> Result<Value, DomainStateError> {
    let repository = DomainRepository::new(db, server_id);
    /*
    CDXC:SessionFork 2026-09-11 WHY:
    Callers hand this the presentation-scoped list (`list_presentation_sessions`),
    which omits the closed rows that supersession and branch counts still depend
    on. Families therefore come from the narrow fork-row read over the whole
    registry, exactly as the per-session delta below derives them.
    */
    let families = read_session_fork_families(db, server_id)?;
    let attention_event_ids = stored_attention_event_ids(&sessions);
    let revision = read_presentation_revision(db)?;
    let mut background_sessions = std::collections::HashSet::new();
    let (mut snapshot, raw_sessions) = repository.with_project_metadata(|projects| {
        let supervisor_projects: std::collections::HashSet<&str> = projects
            .iter()
            .filter(|project| crate::autopilot::is_supervisor_project(project))
            .filter_map(|project| project.get("projectId").and_then(Value::as_str))
            .collect();
        for session in &sessions {
            let project_id = session
                .get("projectId")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if crate::worker_alerts::is_background_session_in_project(
                supervisor_projects.contains(project_id),
                session,
            ) {
                if let Some(session_id) = session.get("sessionId").and_then(Value::as_str) {
                    background_sessions.insert((project_id.to_string(), session_id.to_string()));
                }
            }
        }
        project_snapshot_with_families_and_raw(
            projects,
            sessions,
            &families,
            revision,
            sidebar_v2_selected,
        )
    })?;
    insert_attention_notification_ids_presentation_payload(
        &mut snapshot,
        db,
        &attention_event_ids,
    )?;
    insert_delayed_send_presentation_payload(db, &mut snapshot)?;
    crate::close_after_done::insert_close_after_done_presentation_payload(&mut snapshot, db);
    crate::coordinators::insert_coordinator_presentation_payload_with_raw_sessions(
        &mut snapshot,
        db,
        &repository,
        Some(&raw_sessions),
    );
    drop(raw_sessions);
    crate::agents::lead_links::insert_lead_presentation_payload(&mut snapshot, db);
    crate::agents::subworker_links::insert_subworker_presentation_payload(
        &mut snapshot,
        db,
        &repository,
    );
    crate::chief::insert_chief_presentation_payload(&mut snapshot, db);
    // After the coordinator fields: the verdict reads the session's role from them.
    insert_attention_alerts_presentation_payload(&mut snapshot, &background_sessions);
    insert_session_chat_queue_presentation_payload(&mut snapshot, db);
    insert_session_chat_draft_presentation_payload(&mut snapshot, db);
    insert_session_agent_note_presentation_payload(&mut snapshot, db);
    insert_stashed_prompt_counts_presentation_payload(&mut snapshot, db);
    insert_auto_settle_window_presentation_payload(&mut snapshot, auto_settle_after_days);
    insert_workspace_groups_presentation_payload(&mut snapshot, db)?;
    insert_sidebar_project_collections_presentation_payload(&mut snapshot, db)?;
    insert_sidebar_spaces_presentation_payload(&mut snapshot, db)?;
    insert_sidebar_workspaces_presentation_payload(&mut snapshot, db)?;
    insert_sidebar_spaces_enabled_presentation_payload(&mut snapshot, sidebar_spaces_enabled);
    insert_manual_session_order_presentation_payload(&mut snapshot, db)?;
    insert_custom_session_tags_presentation_payload(&mut snapshot, db)?;
    Ok(snapshot)
}

/// Narrow projection for `onlySessions` callers that opt into `sessionsOnly: true` (such as
/// remote coordinator polling every 3s): projects only the named session rows and skips
/// projecting hundreds of unrelated projects, folder mount checks, groups, spaces, collections,
/// workspaces, and extension payloads. Every returned session row matches the full snapshot.
pub fn read_sessions_only_presentation_snapshot(
    db: &Connection,
    server_id: &str,
    sidebar_v2_selected: bool,
    sessions: Vec<Value>,
) -> Result<Value, DomainStateError> {
    let repository = DomainRepository::new(db, server_id);
    let revision = read_presentation_revision(db)?;
    let generated_at = now_iso();
    if sessions.is_empty() {
        return Ok(json!({
            "capabilities": presentation_capabilities(sidebar_v2_selected),
            "generatedAt": generated_at,
            "groups": [],
            "projects": [],
            "revision": revision,
            "sessions": [],
        }));
    }
    let families = read_session_fork_families(db, server_id)?;
    let attention_event_ids = stored_attention_event_ids(&sessions);
    let mut background_sessions = std::collections::HashSet::new();
    let mut raw_sessions: HashMap<(String, String), Value> = HashMap::new();
    let mut snapshot = repository.with_project_metadata(|projects| {
        let mut sessions_by_project: HashMap<Option<String>, Vec<Value>> = HashMap::new();
        for session in sessions {
            sessions_by_project
                .entry(string_field(&session, "projectId"))
                .or_default()
                .push(session);
        }
        let mut needed_projects: Vec<(String, &Value)> = projects
            .iter()
            .filter(|project| should_include_presentation_project(project))
            .filter(|project| {
                project
                    .get("projectId")
                    .and_then(Value::as_str)
                    .is_some_and(|id| sessions_by_project.contains_key(&Some(id.to_string())))
            })
            .map(|project| (project_sort_key(project), project))
            .collect();
        needed_projects.sort_by(|left, right| left.0.cmp(&right.0));
        let mut presentation_sessions = Vec::new();
        for (_, project) in needed_projects {
            let project_id = string_field(project, "projectId").unwrap_or_default();
            let group_id = default_group_id(&project_id);
            let is_supervisor = crate::autopilot::is_supervisor_project(project);
            let mut project_sessions = sessions_by_project
                .remove(&Some(project_id.clone()))
                .unwrap_or_default();
            for session in &project_sessions {
                if crate::worker_alerts::is_background_session_in_project(is_supervisor, session) {
                    if let Some(session_id) = session.get("sessionId").and_then(Value::as_str) {
                        background_sessions.insert((project_id.clone(), session_id.to_string()));
                    }
                }
            }
            project_sessions = select_presentation_sessions(project_sessions);
            project_sessions.sort_by_cached_key(session_sort_key);
            for session in project_sessions {
                let mut presentation_session =
                    project_presentation_session(project, &group_id, &session, &generated_at);
                if let (Some(output), Some(session_id)) = (
                    presentation_session.as_object_mut(),
                    string_field(&session, "sessionId"),
                ) {
                    families.insert_fork_fields(&session_id, output);
                    raw_sessions.insert((project_id.clone(), session_id), session);
                }
                presentation_sessions.push(presentation_session);
            }
        }
        json!({
            "capabilities": presentation_capabilities(sidebar_v2_selected),
            "generatedAt": generated_at,
            "groups": [],
            "projects": [],
            "revision": revision,
            "sessions": presentation_sessions,
        })
    })?;
    insert_attention_notification_ids_presentation_payload(
        &mut snapshot,
        db,
        &attention_event_ids,
    )?;
    insert_delayed_send_presentation_payload(db, &mut snapshot)?;
    crate::close_after_done::insert_close_after_done_presentation_payload(&mut snapshot, db);
    crate::coordinators::insert_coordinator_presentation_payload_with_raw_sessions(
        &mut snapshot,
        db,
        &repository,
        Some(&raw_sessions),
    );
    drop(raw_sessions);
    crate::agents::lead_links::insert_lead_presentation_payload(&mut snapshot, db);
    crate::agents::subworker_links::insert_subworker_presentation_payload(
        &mut snapshot,
        db,
        &repository,
    );
    crate::chief::insert_chief_presentation_payload(&mut snapshot, db);
    insert_attention_alerts_presentation_payload(&mut snapshot, &background_sessions);
    insert_session_chat_queue_presentation_payload(&mut snapshot, db);
    insert_session_chat_draft_presentation_payload(&mut snapshot, db);
    insert_session_agent_note_presentation_payload(&mut snapshot, db);
    insert_stashed_prompt_counts_presentation_payload(&mut snapshot, db);
    Ok(snapshot)
}

pub fn list_previous_sessions(
    db: &Connection,
    server_id: &str,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    list_previous_sessions_with_chat_matches(db, server_id, params, &[], true)
}

/// `list_previous_sessions` with the chats whose words match the query (`chatSearch`): closed
/// ones join the list with their `chatMatch`, and every match, open sessions' included, is also
/// sent as `chatMatches` for the client to mark its open rows. Without `outside_chats` (Read chats
/// from outside Ghostex off), conversations imported from outside Ghostex are left out
/// (CDXC:AgentDataAccess 2026-11-29 in agent_data_access.rs).
pub fn list_previous_sessions_with_chat_matches(
    db: &Connection,
    server_id: &str,
    params: &Map<String, Value>,
    chat_matches: &[Value],
    outside_chats: bool,
) -> Result<Value, DomainStateError> {
    let repository = DomainRepository::new(db, server_id);
    // A restore asks for one closed ID. Always consult the complete lineage graph
    // because an active descendant can supersede this row. With imports disabled,
    // preserve the filtered lineage when outside rows actually exist.
    if params.get("exactSession") == Some(&Value::Bool(true)) {
        if let (Some(project), Some(id)) = (
            params.get("projectId").and_then(Value::as_str),
            params.get("query").and_then(Value::as_str),
        ) {
            if outside_chats
                || !db
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM sessions
                     WHERE json_extract(runtimeSettingsJson, '$.externalSession') = 1)",
                        [],
                        |row| row.get::<_, bool>(0),
                    )
                    .unwrap_or(true)
            {
                let rows = repository.get_session(project, id)?.into_iter().collect();
                let families = read_session_fork_families(db, server_id)?;
                let mut exact = params.clone();
                exact.insert("includeActive".into(), json!(false));
                exact.insert("includePrevious".into(), json!(true));
                let mut result = repository.try_with_project_metadata(|projects| {
                    search_previous_with_families(
                        projects,
                        rows,
                        &exact,
                        &[],
                        &|_| false,
                        &families,
                    )
                })?;
                result["projects"] = json!([]);
                return Ok(result);
            }
        }
    }
    let mut sessions = repository.list_session_search_rows()?;
    if !outside_chats {
        sessions.retain(|session| !crate::agent_data_access::is_imported_session(session));
    }
    let mut previous_params = params.clone();
    previous_params.insert("includeActive".to_string(), Value::Bool(false));
    previous_params.insert("includePrevious".to_string(), Value::Bool(true));
    // Coordinator threads and the chats with Flow are left out of Previous Sessions and its search,
    // chat matches included (CDXC:Coordinators 2026-12-05 DECISION in coordinators/user_lists.rs,
    // `is_flow_chat` in flow_agent/chat.rs). A query that is the
    // session's own id still finds it: that is how every lookup by id asks (the restore of a
    // thread, a coordinator's `reopen`, a session link), on this version and older clients alike.
    let id_query = params
        .get("query")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string();
    let threads = crate::coordinators::ThreadSessions::read(db);
    let is_hidden_thread = |session: &Value| {
        string_field(session, "sessionId").as_deref() != Some(id_query.as_str())
            && (threads.left_out_of_search(session) || crate::flow_agent::is_flow_chat(session))
    };
    let hidden_keys = sessions
        .iter()
        .filter(|session| is_hidden_thread(session))
        .map(|session| {
            (
                string_field(session, "projectId").unwrap_or_default(),
                string_field(session, "sessionId").unwrap_or_default(),
            )
        })
        .collect::<std::collections::HashSet<_>>();
    let chat_matches = chat_matches
        .iter()
        .filter(|found| {
            !hidden_keys.contains(&(
                string_field(found, "projectId").unwrap_or_default(),
                string_field(found, "sessionId").unwrap_or_default(),
            ))
        })
        .cloned()
        .collect::<Vec<_>>();
    let chat_matches = chat_matches.as_slice();
    let (project_options, mut result) = repository.try_with_project_metadata(|projects| {
        let project_options = {
            let session_project_ids = sessions
                .iter()
                .filter(|session| !is_hidden_thread(session))
                .filter_map(|session| session.get("projectId").and_then(Value::as_str))
                .collect::<std::collections::HashSet<_>>();
            projects
                .iter()
                .filter(|project| {
                    project.get("visibility").and_then(Value::as_str) != Some("hidden")
                })
                .filter(|project| {
                    project
                        .get("projectId")
                        .and_then(Value::as_str)
                        .is_some_and(|id| session_project_ids.contains(id))
                })
                .map(|project| {
                    json!({
                        "projectId": project["projectId"], "name": project["name"], "path": project["path"]
                    })
                })
                .collect::<Vec<_>>()
        };
        let result = search_previous_sessions_with_chat_matches(
            projects,
            sessions,
            &previous_params,
            chat_matches,
            &is_hidden_thread,
        )?;
        Ok((project_options, result))
    })?;
    result["projects"] = json!(project_options);
    if !chat_matches.is_empty() {
        result["chatMatches"] = Value::Array(
            chat_matches
                .iter()
                .map(|found| {
                    let mut fields = chat_match_fields(found);
                    fields["projectId"] = found["projectId"].clone();
                    fields["sessionId"] = found["sessionId"].clone();
                    fields
                })
                .collect(),
        );
    }
    Ok(result)
}

/// Whether a chat from outside Ghostex still has the folder and the transcript it needs to open.
fn outside_chat_opens(session: &Value) -> bool {
    let path = |pointer: &str| session.pointer(pointer).and_then(Value::as_str);
    path("/cwd").is_some_and(|path| std::path::Path::new(path).is_dir())
        && path("/runtimeSettings/agentSessionPath")
            .is_some_and(|path| std::path::Path::new(path).is_file())
}

/// Every closed chat Previous Sessions lists, newest first, as the rows of `/api/readSearchNames`
/// (search_names.rs).
pub(crate) fn closed_chat_names(
    db: &Connection,
    server_id: &str,
    outside_chats: bool,
) -> Result<Vec<Value>, DomainStateError> {
    let repository = DomainRepository::new(db, server_id);
    let sessions = repository.list_session_search_rows()?;
    let families = SessionForkFamilies::build(&sessions);
    let threads = crate::coordinators::ThreadSessions::read(db);
    repository.try_with_project_metadata(|projects| {
        let projects_by_id = search_projects_by_id(projects);
        let mut named: Vec<(String, Value)> = sessions
            .iter()
            .filter(|session| {
                is_previous_session_history_candidate(session)
                    && (outside_chats || !crate::agent_data_access::is_imported_session(session))
                    && !threads.left_out_of_search(session)
                    && !crate::flow_agent::is_flow_chat(session)
            })
            .filter_map(|session| {
                let session_id = string_field(session, "sessionId")?;
                if families.is_superseded(&session_id) {
                    return None;
                }
                let project = projects_by_id
                    .get(&session.get("projectId").and_then(Value::as_str))
                    .copied();
                let titles = project_session_title(session);
                let title = ["displayTitle", "primaryTitle", "title"]
                    .into_iter()
                    .find_map(|key| {
                        titles
                            .get(key)
                            .and_then(Value::as_str)
                            .filter(|title| !title.trim().is_empty())
                            .map(str::to_string)
                    })
                    .or_else(|| string_field(session, "title"))?;
                let closed_at = previous_session_closed_at(session);
                let row = json!([
                    session["projectId"],
                    session_id,
                    title,
                    closed_at,
                    session_agent_icon(project, session)
                        .or_else(|| string_field(session, "agentId"))
                        .unwrap_or_default(),
                    project
                        .and_then(|project| string_field(project, "name"))
                        .unwrap_or_default(),
                    match crate::agent_data_access::is_imported_session(session) {
                        false => 0,
                        true if outside_chat_opens(session) => 1,
                        true => 2,
                    },
                    session
                        .get("sessionTag")
                        .and_then(Value::as_str)
                        .filter(|tag| !tag.is_empty())
                        .unwrap_or(if is_favorite(session) { "favorite" } else { "" }),
                ]);
                Some((closed_at, row))
            })
            .collect();
        named.sort_by(|a, b| b.0.cmp(&a.0));
        Ok(named.into_iter().map(|(_, row)| row).collect())
    })
}

pub fn build_presentation_project_delta(
    repository: &DomainRepository<'_>,
    project_id: &str,
    delta_type: &str,
) -> Result<Value, DomainStateError> {
    let Some(project) = repository.get_project(project_id)? else {
        return Ok(json!({
            "projectId": project_id,
            "type": "projectRemoved",
        }));
    };
    if !should_include_presentation_project(&project) {
        return Ok(json!({
            "projectId": project_id,
            "type": "projectRemoved",
        }));
    }
    let mut row = project_presentation_project(&project);
    crate::settings_sync::insert_main_computer(&mut row, repository.connection());
    Ok(json!({
        "domainProject": project,
        "project": row,
        "type": delta_type,
    }))
}

pub fn build_presentation_session_delta(
    db: &Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
) -> Result<Value, DomainStateError> {
    session_delta_with_families(db, repository, project_id, session_id, &mut None)
}

pub(crate) fn session_delta_with_families(
    db: &Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    families: &mut Option<Arc<SessionForkFamilies>>,
) -> Result<Value, DomainStateError> {
    // The session projection reads the project's settings, never its restorable session history
    // (the 130 KB column only `domainProject` in a project delta carries).
    let project = repository.get_project_without_session_history(project_id)?;
    let session = repository.get_session(project_id, session_id)?;
    let (Some(project), Some(session)) = (project, session) else {
        return Ok(json!({
            "projectId": project_id,
            "sessionId": session_id,
            "type": "sessionRemoved",
        }));
    };
    if !should_include_presentation_project(&project)
        || !should_include_presentation_session(&session)
    {
        return Ok(json!({
            "projectId": project_id,
            "sessionId": session_id,
            "type": "sessionRemoved",
        }));
    }
    let mut presentation_session = project_presentation_session(
        &project,
        &default_group_id(project_id),
        &session,
        &now_iso(),
    );
    insert_attention_notification_id(
        &mut presentation_session,
        db,
        stored_attention_event_id(&session).as_deref(),
    )?;
    insert_delayed_send_session_projection(db, &mut presentation_session)?;
    crate::close_after_done::insert_close_after_done_session_projection(
        &mut presentation_session,
        db,
    );
    crate::coordinators::insert_coordinator_session_projection(
        &mut presentation_session,
        db,
        repository,
        &session,
    );
    crate::agents::lead_links::insert_lead_session_projection(&mut presentation_session, db);
    crate::agents::subworker_links::insert_subworker_session_projections(
        std::slice::from_mut(&mut presentation_session),
        db,
        repository,
    );
    crate::chief::insert_chief_session_projection(&mut presentation_session, db);
    let is_background = crate::worker_alerts::is_background_session_in_project(
        crate::autopilot::is_supervisor_project(&project),
        &session,
    );
    insert_attention_alerts(&mut presentation_session, is_background);
    insert_session_chat_queue_session_projection(
        &mut presentation_session,
        db,
        project_id,
        session_id,
    );
    insert_session_chat_draft_session_projection(
        &mut presentation_session,
        db,
        project_id,
        session_id,
    );
    insert_session_agent_note_session_projection(&mut presentation_session, db);
    insert_stashed_prompt_count_session_projection(&mut presentation_session, db);
    /*
    CDXC:SessionFork 2026-08-28:
    A delta must carry the branch shape too, or the first update after a fork
    would silently strip the badge the snapshot had just published. The family
    derivation needs the whole registry, including closed ancestors. The
    snapshot and delta share the lineage-revision cache in fork_family_cache.
    */
    if let Some(output) = presentation_session.as_object_mut() {
        let families = match families {
            Some(families) => families,
            slot => slot.insert(read_session_fork_families(db, &repository.server_id)?),
        };
        families.insert_fork_fields(session_id, output);
    }
    Ok(json!({
        "session": presentation_session,
        "type": "sessionPresentationChanged",
    }))
}

static PRESENTATION_REVISION_WRITE_GEN: AtomicU64 = AtomicU64::new(1);

/// Monotonic in-process generation bumped on every `increment_presentation_revision` call.
pub(crate) fn presentation_revision_write_generation() -> u64 {
    PRESENTATION_REVISION_WRITE_GEN.load(Ordering::Acquire)
}

pub fn increment_presentation_revision(db: &Connection) -> Result<i64, DomainStateError> {
    reserve_presentation_revisions(db, 1)
}

/// Last revision in a contiguous batch of ordinary client events.
pub(crate) fn reserve_presentation_revisions(
    db: &Connection,
    count: i64,
) -> Result<i64, DomainStateError> {
    debug_assert!(count > 0);
    /*
    Independent request connections must allocate distinct revisions. A single
    UPSERT statement holds SQLite's writer serialization through the increment
    and returns that statement's value, avoiding the old read/then-upsert race.
    Missing, invalid, or non-positive legacy values retain the prior effective
    "revision 1, then increment to 2" behavior.
    */
    let revision = db
        .query_row(
            r#"
        INSERT INTO metadata (key, value, updatedAt)
        VALUES (?1, 1 + ?3, ?2)
        ON CONFLICT(key) DO UPDATE SET
          value = CASE
            WHEN CAST(metadata.value AS INTEGER) > 0
              THEN CAST(metadata.value AS INTEGER) + ?3
            ELSE 1 + ?3
          END,
          updatedAt = excluded.updatedAt
        RETURNING CAST(value AS INTEGER)
        "#,
            rusqlite::params!["presentationRevision", now_iso(), count],
            |row| row.get::<_, i64>(0),
        )
        .map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("SQLite presentation error: {error}"),
        })?;
    PRESENTATION_REVISION_WRITE_GEN.fetch_add(1, Ordering::AcqRel);
    if let Some(db_path) = db.path().filter(|path| !path.is_empty()) {
        let track = presentation_db_write_track(db_path);
        track.revision_write_gen.fetch_add(1, Ordering::AcqRel);
        track.remember_presentation_rev_rowid_if_unset(db);
    }
    invalidate_presentation_snapshot_cache(db);
    Ok(revision)
}

pub fn read_presentation_revision(db: &Connection) -> Result<i64, DomainStateError> {
    let value = db
        .query_row(
            "SELECT value FROM metadata WHERE key = ?1",
            ["presentationRevision"],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("SQLite presentation error: {error}"),
        })?;
    Ok(value
        .and_then(|text| text.parse::<i64>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(1))
}

#[cfg(test)]
pub(crate) fn project_snapshot(
    projects: Vec<Value>,
    sessions: Vec<Value>,
    revision: i64,
    sidebar_v2_selected: bool,
) -> Value {
    /*
    CDXC:SessionFork 2026-08-28:
    Derived once over every registry row, then stamped onto each projected
    session, so live sidebar cards carry the same branch shape the Previous
    Sessions list publishes instead of learning about forks only after a row
    closes.
    */
    let families = SessionForkFamilies::build(&sessions);
    project_snapshot_with_families(
        &projects,
        sessions,
        &families,
        revision,
        sidebar_v2_selected,
    )
}

/// `project_snapshot` with the fork families supplied by the caller, for the
/// case where `sessions` is a presentation-scoped subset of the registry the
/// families were derived from.
/// Recent Projects needs the same visibility and stopped-session cap as the sidebar,
/// but none of the per-chat decorations, transcripts or coordinator state.
pub(crate) fn open_project_inventory(
    repository: &DomainRepository<'_>,
) -> Result<Value, DomainStateError> {
    let mut by_project: HashMap<String, Vec<Value>> = HashMap::new();
    for session in repository.list_presentation_sessions()? {
        if let Some(id) = string_field(&session, "projectId") {
            by_project.entry(id).or_default().push(session);
        }
    }
    let mut listed: Vec<(String, String)> = Vec::new();
    for (project_id, sessions) in by_project {
        for session in select_presentation_sessions(sessions) {
            if let Some(session_id) = string_field(&session, "sessionId") {
                listed.push((project_id.clone(), session_id));
            }
        }
    }
    let counts = crate::coordinators::own_session_counts(repository.connection(), &listed)?;
    repository.with_project_metadata(|projects| {
        let mut visible: Vec<_> = projects
            .iter()
            .filter(|p| should_include_presentation_project(p))
            .collect();
        visible.sort_by_cached_key(|p| project_sort_key(p));
        let mounts = crate::project_folder_mounts::mounts();
        let projects: Vec<Value> = visible
            .into_iter()
            .map(|p| {
                let mut row = project_presentation_project_with_mounts(p, mounts.as_deref());
                let id = string_field(p, "projectId").unwrap_or_default();
                row["sessionCount"] = json!(counts.get(&id).copied().unwrap_or(0));
                row
            })
            .collect();
        json!({"projects":projects})
    })
}

#[cfg(test)]
pub(crate) fn project_snapshot_with_families(
    projects: &[Value],
    sessions: Vec<Value>,
    families: &SessionForkFamilies,
    revision: i64,
    sidebar_v2_selected: bool,
) -> Value {
    project_snapshot_with_families_and_raw(
        projects,
        sessions,
        families,
        revision,
        sidebar_v2_selected,
    )
    .0
}

fn project_snapshot_with_families_and_raw(
    projects: &[Value],
    sessions: Vec<Value>,
    families: &SessionForkFamilies,
    revision: i64,
    sidebar_v2_selected: bool,
) -> (Value, HashMap<(String, String), Value>) {
    let generated_at = now_iso();
    /*
    CDXC:StateSync 2026-11-10 WHY:
    The snapshot was 18% of gxserver's busy time with phones polling. It deep copied all 386
    projects (with their restorable history) to show 29, and sorted them by a String key built
    afresh for every comparison. The projects are now borrowed from the project cache, the parked
    and hidden ones are dropped before sorting (filtering keeps the order of the rest), and each
    key is built once (here, and `sort_by_cached_key` for a project's sessions). Both sorts are
    stable like the `sort_by_key` they replace, so the order is the same.
    */
    let mut projects_sorted: Vec<(String, &Value)> = projects
        .iter()
        .filter(|project| should_include_presentation_project(project))
        .map(|project| (project_sort_key(project), project))
        .collect();
    projects_sorted.sort_by(|left, right| left.0.cmp(&right.0));
    /*
    CDXC:StateSync 2026-10-23 WHY:
    Each project used to scan the whole session list and deep-copy its own rows out of it, so every connecting client's first snapshot held its hydrated rows twice (and walked them once per project). The rows are moved into their project's list once, in list order, which keeps each project's rows and their order exactly as the scan picked them.
    */
    let mut sessions_by_project: HashMap<Option<String>, Vec<Value>> = HashMap::new();
    for session in sessions {
        sessions_by_project
            .entry(string_field(&session, "projectId"))
            .or_default()
            .push(session);
    }
    let mut presentation_projects = Vec::new();
    let mut groups = Vec::new();
    let mut presentation_sessions = Vec::new();
    let mut raw_sessions: HashMap<(String, String), Value> = HashMap::new();
    // Take one live kernel mount-table snapshot for this projection pass so projecting hundreds of
    // projects does not re-read `getmntinfo`/`/proc/self/mounts` per project and never reuses a
    // stale cross-pass table.
    let mounts = (!projects_sorted.is_empty())
        .then(crate::project_folder_mounts::mounts)
        .flatten();
    /*
    CDXC:Projects 2026-06-24-12:27:
    Parked Recent Projects remain durable gxserver projects but are not
    active sidebar presentation groups. The only sidebar drawer source for
    them is `/api/listRecentProjects`, which returns explicit path-bearing
    rows instead of deriving recency from inactive sessions or labels.
    (`should_include_presentation_project` above.)
    */
    for (project_sort, project) in projects_sorted {
        let project_id = string_field(project, "projectId").unwrap_or_default();
        let group_id = default_group_id(&project_id);
        let mut project_sessions = sessions_by_project
            .remove(&Some(project_id.clone()))
            .unwrap_or_default();
        project_sessions = select_presentation_sessions(project_sessions);
        project_sessions.sort_by_cached_key(session_sort_key);
        let project_presentation_sessions = project_sessions
            .into_iter()
            .map(|session| {
                let mut presentation_session =
                    project_presentation_session(project, &group_id, &session, &generated_at);
                if let (Some(output), Some(session_id)) = (
                    presentation_session.as_object_mut(),
                    string_field(&session, "sessionId"),
                ) {
                    families.insert_fork_fields(&session_id, output);
                    raw_sessions.insert((project_id.clone(), session_id), session);
                }
                presentation_session
            })
            .collect::<Vec<_>>();
        groups.push(json!({
            "groupId": group_id,
            "projectId": project_id,
            "sessionIds": project_presentation_sessions
                .iter()
                .filter_map(|session| string_field(session, "sessionId"))
                .collect::<Vec<_>>(),
            "sortKey": format!("{project_sort}:active"),
            "title": "Active",
        }));
        presentation_projects.push(project_presentation_project_with_mounts(
            project,
            mounts.as_deref(),
        ));
        presentation_sessions.extend(project_presentation_sessions);
    }
    (
        json!({
            "capabilities": presentation_capabilities(sidebar_v2_selected),
            "generatedAt": generated_at,
            "groups": groups,
            "projects": presentation_projects,
            "revision": revision,
            "sessions": presentation_sessions,
        }),
        raw_sessions,
    )
}

/*
CDXC:StateSync 2026-07-29-00:00:
Capabilities are machine-scoped: a GPUI sidebar merges snapshots from several
gxservers, and an older remote daemon simply omits this object. Sidebar V2 hides
settle/snooze affordances and classifies nothing as settled for those machines
instead of inventing lifecycle out of derived data.
*/
pub fn presentation_capabilities(sidebar_v2_selected: bool) -> Value {
    json!({
        /*
        CDXC:Notifications 2026-10-31 WHY:
        `attentionNotificationId` promises that this daemon looks up `attention.notificationId` on every published attention (`insert_attention_notification_id` in payload_inserts.rs).
        With the flag, a missing id means no row to link right now, never "guess one"; without it a client has no exact link at all.
        */
        "attentionNotificationId": true,
        /*
        CDXC:SessionStatus 2026-10-31 WHY:
        `awaitingAnswer` promises that this daemon publishes `awaitingAnswer` on a running session holding a question card, so a client may read its absence as "no card". Without the flag the client cannot tell "no card" from "too old to say".
        */
        "awaitingAnswer": true,
        // `/api/draftWorktree` looks into a draft before it closes one that was left as unused.
        "unusedDrafts": true,
        /*
        CDXC:Git 2026-07-29-00:00:
        `sessionGitStatus` promises the `gitStatus` FIELD exists on this
        machine's sessions when their cwd is a git checkout, not that any
        particular session has one. Sidebar V2 uses it to decide whether an
        empty card row means "no git state" or "this daemon is too old to know".

        CDXC:StateSync 2026-07-29:
        That promise is exactly what the version gate takes away, so the flag
        follows the gate rather than the build: a daemon configured for Sidebar
        V1 runs no git/`gh` probe, so it has no git data to give and says so.
        The alternative — advertising `true` from a daemon that will never probe
        — turns the flag into a lie a remote V2 client cannot detect, and its
        cards would wait forever on branch/± /PR data that is not coming.
        Answering `false` instead lands in the path V2 already has (and tests)
        for a daemon too old to probe: the row renders byte-identically to a
        session with no git state, and the client also stops rendering any stale
        `gitStatus` this daemon still carries in its process cache from an
        earlier V2 stretch — which is why those cached values are left published
        rather than stripped session by session.

        NOTE for remote machines: a headless gxserver has no sidebar and so no
        `native-sidebar-settings.json`, which reads as V1. Such a daemon now
        publishes no git data and advertises none; giving remote daemons a way to
        opt in is deliberately left as its own decision, not smuggled in here as
        a "remote means V2" exception.
        */
        "sessionGitStatus": sidebar_v2_selected,
        "sessionSettlement": true,
        "sessionSnooze": true,
        /*
        CDXC:Sidebar 2026-12-05 DECISION:
        User (Q507, "A, hide"): the phone offers the Project sidebar's Session order (`projectSessionOrder`) only for a computer that can take it, and otherwise keeps recent activity and says what to update. `projectSessionOrder` promises this computer orders its Project sidebar by that setting and syncs it (Sidebar organization sync); a phone ignores a flag it does not know.
        SEE-ALSO: apps/mobile/app/src/settingsSync/sidebarOrganization.ts (`takesProjectSessionOrder`).
        */
        "projectSessionOrder": true,
        // Mutes hide dots here and a Space can be muted (inbox_list/mutes.rs): a phone offers neither
        // Mute for an older computer.
        "mutes": true,
        // This computer says when the user made a coordinator main (coordinators/main_coordinator.rs).
        // Where none of a project's computers does, a phone keeps one gold crown per computer: Make
        // Main could not move a joined one (apps/mobile/app/src/contract/oneMainCoordinator.ts).
        "oneMainCoordinator": true,
        /*
        CDXC:Spaces 2026-08-27:
        `spaces` promises `/api/readSidebarSpaces` and `/api/updateSidebarSpaces`
        exist on this machine, so a client can render this daemon's Space row and
        its Spaces context submenu instead of failing those calls on an older
        daemon. A daemon without the flag has no Spaces at all, and its section
        shows its full unfiltered project list — not even the built-in Other view.
        */
        "spaces": true,
        /*
        CDXC:Workspaces 2026-10-09 WHY:
        `workspaces` promises `sidebarWorkspaces` in the snapshot, `workspaceId` on projects and
        Spaces, and the workspace routes (`/api/readWorkspaces` … `/api/moveProjectToWorkspace`).
        A client viewing a daemon without it shows that machine's projects and Spaces unfiltered
        and offers no workspace tile or Move to workspace, which is also what the Workspaces
        built-in extension being off means, so the flag follows that switch.
        */
        "workspaces": crate::workspaces::workspaces_feature_enabled(),
        /*
        CDXC:Worktrees 2026-07-29-00:00:
        `worktreeSessions` promises `/api/createWorktreeSession` and
        `/api/removeSessionWorktree` exist on this machine, so Sidebar V2 can
        offer "New worktree session…" and the worktree cleanup prompt for its
        projects instead of failing the call on an older daemon.
        */
        "worktreeSessions": true,
        /*
        CDXC:AgentProviders 2026-11-24 WHY:
        `nativeModeSwitch` promises `/api/switchSessionCliToAcp` (with mid-reply queueing and
        cancellation) exists on this computer, so clients hide the Switch to Native offer and phone
        Native announcement on older remote servers instead of offering a switch they cannot run.
        */
        "nativeModeSwitch": true,
    })
}

pub fn should_include_presentation_project(project: &Value) -> bool {
    /*
    CDXC:Projects 2026-06-30-21:23:
    Active sidebar/project inventory is gxserver-owned. Parked Recent Projects and hidden system carrier projects stay durable for domain/session ownership, but presentation snapshots and deltas must remove them so macOS, GPUI, CLI, and React Native Android do not independently invent visibility filters.
    */
    project.get("isRecentProject").and_then(Value::as_bool) != Some(true)
        && string_field(project, "visibility").as_deref() != Some("hidden")
        && string_field(project, "systemKind").as_deref() != Some("remoteAttachCarrier")
}
