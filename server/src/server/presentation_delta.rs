use super::*;
use crate::domain::repository::project::{PROJECT_CHANGED_DURING_UPDATE, PROJECT_UPDATE_ATTEMPTS};
use crate::domain::DomainResult;
use crate::session_chat_follower::{
    stop_session_chat_follower, sync_session_chat_follower_for_session,
};
use crate::sidebar_hud::SidebarAgentRosterUpdate;

#[derive(Default)]
pub(crate) struct PresentationBatch {
    events: Vec<Value>,
    sessions: Vec<(usize, String, String)>,
    pub(crate) work_mode_changes: std::collections::HashSet<String>,
}
impl PresentationBatch {
    pub(crate) fn push(&mut self, event: Value) {
        self.events.push(event);
    }
}

/// Build complete events inside the data transaction, including any failed
/// projection or revision write in its rollback. Publish in revision order
/// after commit. Callers only supply event-specific fields.
pub(crate) fn presentation_write<T>(
    state: &AppState,
    db: &rusqlite::Connection,
    write: impl FnOnce(&mut PresentationBatch) -> std::result::Result<T, DomainStateError>,
) -> std::result::Result<T, DomainStateError> {
    let _sequence = lock_presentation_event_sequence(state)?;
    let tx = rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)
        .map_err(crate::domain::sql_error)?;
    let mut batch = PresentationBatch::default();
    let result = write(&mut batch)?;
    let mut events = batch.events;
    // Use the final lineage once, including any order changes to duplicate legacy IDs.
    let mut families = None;
    let repository = DomainRepository::new(db, &state.metadata.server_id);
    // Leave room for other producers on the bounded event stream. Sending a
    // large edit as individual frames could disconnect even a fast client.
    let snapshot_needed = events.len() > crate::events::EVENT_STREAM_QUEUE_CAPACITY / 2;
    if snapshot_needed {
        // The named document events still go out to clients that watch those
        // documents directly. The snapshot replaces all project/session deltas.
        events.retain(|event| !event.is_null() && event["type"] != "presentationDelta");
        events.push(json!({"type":"presentationSnapshot"}));
    } else {
        for (slot, pid, sid) in batch.sessions {
            let delta = crate::presentation::session_delta_with_families(
                db,
                &repository,
                &pid,
                &sid,
                &mut families,
            )?;
            events[slot] = json!({"type":"presentationDelta","delta":delta});
        }
    }
    let count = events.len() as i64;
    let first = if count > 0 {
        crate::presentation::reserve_presentation_revisions(db, count)? - count + 1
    } else {
        0
    };
    if snapshot_needed {
        let snapshot = build_snapshot(
            state,
            db,
            &state.metadata.server_id,
            repository.list_presentation_sessions()?,
            session_lifecycle::read_sweep_auto_settle_after_days(&state.paths),
            session_lifecycle::read_sidebar_v2_selected(&state.paths),
            crate::sidebar_spaces::read_sidebar_spaces_enabled(&state.paths),
        )?;
        events.last_mut().expect("snapshot slot")["snapshot"] = snapshot;
    }
    tx.commit().map_err(crate::domain::sql_error)?;
    super::work_mode_sync::forget_published_projects(&batch.work_mode_changes);
    for (i, mut event) in events.into_iter().enumerate() {
        event["revision"] = json!(first + i as i64);
        event["serverId"] = json!(state.metadata.server_id);
        event["protocolVersion"] = json!(GXSERVER_PROTOCOL_VERSION);
        state.event_hub.broadcast(event);
    }
    if count > 0 {
        state.live_activity.poke();
    }
    Ok(result)
}

pub(crate) fn queue_session_change(
    events: &mut PresentationBatch,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
) -> std::result::Result<(), DomainStateError> {
    debug_assert!(!repository.connection().is_autocommit());
    events.sessions.push((
        events.events.len(),
        project_id.to_owned(),
        session_id.to_owned(),
    ));
    events.push(Value::Null);
    Ok(())
}
pub(crate) fn queue_project_change(
    events: &mut PresentationBatch,
    repository: &DomainRepository<'_>,
    project_id: &str,
) -> std::result::Result<(), DomainStateError> {
    let delta = build_presentation_project_delta(repository, project_id, "projectUpdated")?;
    events.push(json!({"type":"presentationDelta","delta":delta}));
    Ok(())
}

/// CDXC:AgentLauncher 2026-12-21 WHY:
/// Even a pin moves projectsRevision. Rebuild from the original request after a miss,
/// including the confirmation and any deferred cleanup. Compare with the first read
/// on every retry so intervening edits never become the baseline for our own write.
pub(crate) fn save_agent_roster<T>(
    state: &AppState,
    repository: &DomainRepository<'_>,
    prepare: impl Fn(&[Value]) -> DomainResult<T>,
    roster: impl Fn(&T) -> Option<&SidebarAgentRosterUpdate>,
    can_retry: impl Fn(&[Value], &[Value]) -> bool,
) -> DomainResult<T> {
    let mut original = None;
    for _ in 0..PROJECT_UPDATE_ATTEMPTS {
        let revision = repository.projects_revision()?;
        let projects = repository.sidebar_projects()?;
        if original
            .as_deref()
            .is_some_and(|first| !can_retry(first, &projects))
        {
            break;
        }
        let mutation = prepare(&projects)?;
        let Some(update) = roster(&mutation) else {
            // A sidebar command or a sync whose keys already match.
            return Ok(mutation);
        };
        if try_save_agent_roster(state, repository, &revision, &projects, update)? {
            return Ok(mutation);
        }
        original.get_or_insert(projects);
    }
    Err(DomainStateError {
        code: "conflict",
        message: PROJECT_CHANGED_DURING_UPDATE.to_string(),
    })
}

/// One shared Settings or sync edit. Only visible projects need a delta. A parked
/// project already has no row in clients and will publish its new settings on restore.
/// Reserve the revisions with the write so a failed save publishes nothing.
fn try_save_agent_roster(
    state: &AppState,
    repository: &DomainRepository<'_>,
    revision: &str,
    projects: &[Value],
    roster: &SidebarAgentRosterUpdate,
) -> DomainResult<bool> {
    use crate::domain::sql_error;
    let db = repository.connection();
    let _event_sequence = lock_presentation_event_sequence(state)?;
    let tx = rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)
        .map_err(sql_error)?;
    let Some(changed) = repository.update_agent_roster(revision, &roster.agents, &roster.order)?
    else {
        tx.rollback().map_err(sql_error)?;
        return Ok(false);
    };
    let mut events = Vec::new();
    for project in projects
        .iter()
        .filter(|p| crate::presentation::should_include_presentation_project(p))
    {
        let id = value_text(project, "projectId")?;
        if !changed.contains(&id) {
            continue;
        }
        // Roster edits cannot change a project's path, icon or visibility. No first-sighting
        // probes or live activity banner refresh are needed.
        events.push(project_delta_event(
            state,
            db,
            repository,
            &id,
            "projectUpdated",
        )?);
    }
    if events.is_empty() && !changed.is_empty() {
        // Only parked copies changed, but one of them may have supplied the old HUD.
        events.push(json!({
            "protocolVersion": GXSERVER_PROTOCOL_VERSION,
            "revision": increment_presentation_revision(db)?,
            "serverId": state.metadata.server_id,
            "type": "globalSidebarCommandsChanged",
        }));
    }
    tx.commit().map_err(sql_error)?;
    for event in events {
        state.event_hub.broadcast(event);
    }
    Ok(true)
}

/// Build under the presentation sequencer. Publish only after any transaction commits.
fn project_delta_event(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    delta_type: &str,
) -> std::result::Result<Value, DomainStateError> {
    let delta = build_presentation_project_delta(repository, project_id, delta_type)?;
    Ok(json!({
        "delta": delta,
        "protocolVersion": GXSERVER_PROTOCOL_VERSION,
        "revision": increment_presentation_revision(db)?,
        "serverId": state.metadata.server_id,
        "type": "presentationDelta",
    }))
}

pub(crate) fn schedule_presentation_project_delta(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    delta_type: &str,
) -> std::result::Result<(), DomainStateError> {
    warm_project_metadata(db, repository, project_id)?;
    let _event_sequence = lock_presentation_event_sequence(state)?;
    state.event_hub.broadcast(project_delta_event(
        state, db, repository, project_id, delta_type,
    )?);
    state.live_activity.poke();
    Ok(())
}
pub(crate) fn warm_project_metadata(
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
) -> std::result::Result<(), DomainStateError> {
    if let Some(project) = repository.get_project_without_session_history(project_id)? {
        warm_project_row(db, &project);
    }
    Ok(())
}

pub(crate) fn warm_project_row(db: &rusqlite::Connection, project: &Value) {
    /*
    CDXC:StateSync 2026-07-29-00:00 (warm widened in the P5 fix
    round):
    A project should reach Sidebar V2 already carrying its `origin` remote, so
    the very delta that announces it lands in the right cross-machine group
    instead of moving there up to a minute later. That is true of a freshly
    registered project AND of one that returns to presentation after being
    parked, whose cache entry the refresh pass evicted while it was away — hence
    the gate is "presentation publishes this project", not "delta_type is
    projectAdded" (see `ensure_published_project_git_remote_probed`).

    This still warms only the FIRST sighting of a path, and it runs outside the
    presentation sequencer below, so no other producer waits on a git spawn;
    every later delta for the same project is a pure cache read.
    */
    /*
    CDXC:Git 2026-08-26:
    Both sidebar versions expose the project's Git origin now: V2 uses it for
    repository grouping and the classic sidebar offers Copy Remote URL. Warm it
    before publishing either version so the menu does not appear a pass later.
    */
    project_git_remote::ensure_published_project_git_remote_probed_and_persist(db, &project, true);
    /*
    CDXC:Icons 2026-07-29 (discovered icons):
    The project's own icon rides the same first-sighting warm, for the same
    reason and under the same gate: a project should reach the sidebar with
    its repository's icon already on it instead of showing a folder glyph
    until the next background pass. Same bounded cost — the warm reads the
    candidate list once per NEW family root and never again.
    */
    project_icon::ensure_published_project_icon_probed(&project);
    // A new project reaches the sidebar with its repos already on it (multi_repo/cache.rs).
    if crate::presentation::should_include_presentation_project(&project) {
        if let Some(key) = crate::multi_repo::extras::repo_key(&project) {
            crate::multi_repo::cache::ensure(&key);
        }
    }
}

/// CDXC:Projects 2026-09-27 WHY:
/// `ghostex create-agent --project-id` started a live agent inside a project parked in Recent Projects, and no sidebar, session list or CLI verb could then show, focus or close it. A new session brings its parked project back to the sidebar first, as resuming an external conversation already did.
pub(crate) fn restore_parked_project_for_new_session(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
) -> std::result::Result<(), DomainStateError> {
    let parked = repository.get_project(project_id)?.is_some_and(|project| {
        project.get("isRecentProject").and_then(Value::as_bool) == Some(true)
    });
    if !parked {
        return Ok(());
    }
    repository.restore_recent_project(project_id)?;
    schedule_presentation_project_delta(state, db, repository, project_id, "projectUpdated")
}

pub(crate) fn schedule_presentation_session_delta(
    state: &AppState,
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
) -> std::result::Result<(), DomainStateError> {
    {
        let _event_sequence = lock_presentation_event_sequence(state)?;
        let delta = build_presentation_session_delta(db, repository, project_id, session_id)?;
        let revision = increment_presentation_revision(db)?;
        state.event_hub.broadcast(json!({
            "delta": delta,
            "protocolVersion": GXSERVER_PROTOCOL_VERSION,
            "revision": revision,
            "serverId": state.metadata.server_id.clone(),
            "type": "presentationDelta",
        }));
    }
    session_change_committed(state, repository, project_id, session_id);
    Ok(())
}

pub(crate) fn session_change_committed(
    state: &AppState,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
) {
    // A session's change may change what a phone's Lock Screen banner shows; the worker reads it soon.
    state.live_activity.poke();
    crate::chat_search::notify_dirty();
    crate::coordinators::follow_turn(state, project_id, session_id);
    match repository.get_session(project_id, session_id) {
        Ok(Some(session)) => {
            sync_zmx_title_observer_for_session(state, &session, "presentation-session-delta");
            sync_session_chat_follower_for_session(state, &session, "presentation-session-delta");
        }
        Ok(None) => {
            stop_zmx_title_observer(state, project_id, session_id, "session-removed");
            stop_session_chat_follower(state, project_id, session_id, "session-removed");
            crate::session_branch_change::forget(project_id, session_id);
        }
        /*
        CDXC:AgentScreenDetection 2026-08-24:
        Only `Ok(None)` means the session is gone. A read error is the database
        being busy, not a removal, and tearing the observers down for it killed
        a healthy chat follower whose respawn then had to wait for some later
        delta to arrive. Leave them running: the session state is unchanged.
        */
        Err(_) => {}
    }
}

pub(crate) fn lock_presentation_event_sequence(
    state: &AppState,
) -> std::result::Result<std::sync::MutexGuard<'_, ()>, DomainStateError> {
    /*
    Every producer shares this short critical section for state projection,
    revision allocation, and event publication. That makes revision order and
    broadcast order identical, including compensating removal/repair deltas,
    while process work and durable lifecycle mutations remain outside it.
    */
    state
        .presentation_event_sequence
        .lock()
        .map_err(|_| DomainStateError::corrupt_state("Presentation event sequencer is poisoned."))
}

/*
CDXC:Spaces 2026-08-27:
Every collections mutation can invalidate the Space document: grouping a
project strips that project's direct Space memberships, and a collection that
just emptied stops existing, so every Space referencing it must let it go. The
collections routes call this immediately after their own broadcast, still
holding the event sequencer, so the repair is published in the same ordered run
rather than waiting for the next client write. The Space broadcast takes its own
revision so revision order stays identical to broadcast order.
*/
pub(crate) fn broadcast_pruned_sidebar_spaces(
    state: &AppState,
    db: &rusqlite::Connection,
    previous_collections: &Value,
    collections: &Value,
) -> std::result::Result<(), DomainStateError> {
    let Some(spaces) = prune_sidebar_spaces_for_collections(db, previous_collections, collections)?
    else {
        return Ok(());
    };
    let revision = increment_presentation_revision(db)?;
    state.event_hub.broadcast(json!({
        "protocolVersion": GXSERVER_PROTOCOL_VERSION,
        "revision": revision,
        "serverId": state.metadata.server_id.clone(),
        "sidebarSpaces": spaces,
        "sidebarSpacesEnabled": crate::sidebar_spaces::read_sidebar_spaces_enabled(&state.paths),
        "type": "sidebarSpacesChanged",
    }));
    Ok(())
}

pub(crate) fn read_presentation_snapshot_in_sequence(
    state: &AppState,
    db: &rusqlite::Connection,
    server_id: &str,
    revision: i64,
    sessions: Vec<Value>,
) -> std::result::Result<Value, DomainStateError> {
    /*
    The session list arrives from the caller's own sync passes; see
    CDXC:StateSync on read_presentation_snapshot. `revision` is the one the caller read before that
    list, so a change committed in between is one the snapshot does not claim to hold.
    */
    let mut snapshot = build_snapshot(
        state,
        db,
        server_id,
        sessions,
        session_lifecycle::read_sweep_auto_settle_after_days(&state.paths),
        session_lifecycle::read_sidebar_v2_selected(&state.paths),
        crate::sidebar_spaces::read_sidebar_spaces_enabled(&state.paths),
    )?;
    snapshot["revision"] = json!(revision);
    Ok(snapshot)
}
#[cfg(test)]
fn full_snapshot_builds_by_db() -> &'static std::sync::Mutex<std::collections::HashMap<String, u64>>
{
    static COUNTS: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, u64>>> =
        std::sync::OnceLock::new();
    COUNTS.get_or_init(Default::default)
}

#[cfg(test)]
fn incremental_snapshot_hits_by_db(
) -> &'static std::sync::Mutex<std::collections::HashMap<String, u64>> {
    static COUNTS: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, u64>>> =
        std::sync::OnceLock::new();
    COUNTS.get_or_init(Default::default)
}

#[cfg(test)]
pub(crate) fn incremental_snapshot_hit_count_for_db(db_path: &str) -> u64 {
    incremental_snapshot_hits_by_db()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(db_path)
        .copied()
        .unwrap_or(0)
}

#[cfg(test)]
pub(crate) fn full_snapshot_build_count_for_db(db_path: &str) -> u64 {
    full_snapshot_builds_by_db()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(db_path)
        .copied()
        .unwrap_or(0)
}

pub(crate) fn build_snapshot(
    state: &AppState,
    db: &rusqlite::Connection,
    server_id: &str,
    sessions: Vec<Value>,
    auto_settle_after_days: Option<f64>,
    sidebar_v2_selected: bool,
    sidebar_spaces_enabled: bool,
) -> std::result::Result<Value, DomainStateError> {
    #[cfg(test)]
    if let Some(path) = db.path().filter(|path| !path.is_empty()) {
        let mut counts = full_snapshot_builds_by_db()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *counts.entry(path.to_string()).or_insert(0) += 1;
    }
    let mut snapshot = read_presentation_snapshot(
        db,
        server_id,
        auto_settle_after_days,
        sidebar_v2_selected,
        sidebar_spaces_enabled,
        sessions,
    )?;
    crate::extensions::ext_api::insert_extension_panels_presentation_payload(&mut snapshot, state);
    crate::extensions::script::service::insert_chat_extensions_presentation_payload(
        &mut snapshot,
        state,
    );
    Ok(snapshot)
}

pub(crate) fn read_sessions_only_presentation_snapshot_in_sequence(
    state: &AppState,
    db: &rusqlite::Connection,
    server_id: &str,
    sessions: Vec<Value>,
) -> std::result::Result<Value, DomainStateError> {
    let sidebar_v2_selected = session_lifecycle::read_sidebar_v2_selected(&state.paths);
    crate::presentation::read_sessions_only_presentation_snapshot(
        db,
        server_id,
        sidebar_v2_selected,
        sessions,
    )
}

/// Reads SQLite's `PRAGMA data_version` so callers can prove no other connection committed between
/// a pre-sequencer session read and acquiring `presentation_event_sequence`.
pub(crate) fn read_db_data_version(db: &rusqlite::Connection) -> Option<i64> {
    db.query_row("PRAGMA data_version", [], |row| row.get::<_, i64>(0))
        .ok()
}

/// Fast-path lookup into the in-memory presentation snapshot cache without reading
/// `list_presentation_sessions()` first.
pub(crate) fn try_get_cached_full_presentation_snapshot_in_sequence(
    state: &AppState,
    db: &rusqlite::Connection,
    server_id: &str,
) -> std::result::Result<
    Option<Arc<crate::presentation::CachedPresentationSnapshot>>,
    DomainStateError,
> {
    Ok(FullSnapshotInputs::read(state, db, server_id)?.cached())
}

/// What a full snapshot depends on, read before any of its rows.
struct FullSnapshotInputs {
    revision: i64,
    auto_settle_after_days: Option<f64>,
    sidebar_v2_selected: bool,
    sidebar_spaces_enabled: bool,
    any_pooled_write_gen: u64,
    cache_key: Option<crate::presentation::PresentationSnapshotCacheKey>,
}

impl FullSnapshotInputs {
    fn read(
        state: &AppState,
        db: &rusqlite::Connection,
        server_id: &str,
    ) -> std::result::Result<Self, DomainStateError> {
        let auto_settle_after_days =
            session_lifecycle::read_sweep_auto_settle_after_days(&state.paths);
        let sidebar_v2_selected = session_lifecycle::read_sidebar_v2_selected(&state.paths);
        let sidebar_spaces_enabled =
            crate::sidebar_spaces::read_sidebar_spaces_enabled(&state.paths);
        // Before the revision and the write generations: a change that lands between these reads
        // then leaves a key nobody asks for again, never a current key on an older list.
        let presentation_changes = state.event_hub.presentation_change_count();
        let revision = crate::presentation::read_presentation_revision(db)?;
        let (cache_key, any_pooled_write_gen) =
            crate::presentation::presentation_snapshot_cache_key(
                db,
                server_id,
                revision,
                auto_settle_after_days,
                sidebar_v2_selected,
                sidebar_spaces_enabled,
                presentation_changes,
            );
        Ok(Self {
            revision,
            auto_settle_after_days,
            sidebar_v2_selected,
            sidebar_spaces_enabled,
            any_pooled_write_gen,
            cache_key,
        })
    }

    fn cached(&self) -> Option<Arc<crate::presentation::CachedPresentationSnapshot>> {
        self.cache_key.as_ref().and_then(|key| {
            crate::presentation::get_cached_presentation_snapshot(key, self.any_pooled_write_gen)
        })
    }
}

/// Reads a full presentation snapshot from the in-memory cache, or builds and caches it, sharing
/// one build between the callers that wait for it.
///
/// CDXC:StateSync 2026-12-26 WHY:
/// Building ran inside the presentation event sequencer. On a computer with 590 projects and 60
/// running agents the list took seconds to build under load, and every session change and most
/// writes waited behind it: the CLI printed "gxserver is busy, retrying" for over two minutes.
/// The sequencer is not needed to read. Every producer writes its rows first and takes its
/// revision after, so a list that reads the revision first and its rows after holds every change
/// up to that revision. It may already hold a newer one, whose own event then repeats it.
///
/// A WebSocket subscriber keeps its own events back across this call and until its frame is
/// queued (`EventClientSender::hold_revisions`), so none can slip in ahead of the list.
///
/// When `prefetched` supplies `(revision_before, data_version_before, total_changes_before, sessions)`
/// read on the same connection with no local mutations, it is reused on a cache miss only if
/// `revision`, `PRAGMA data_version` (other connections), and `db.total_changes()` (this
/// connection, e.g. same-connection repair marker writes) all still match when the build starts;
/// otherwise sessions are re-read cleanly.
pub(crate) fn read_cached_full_presentation_snapshot_in_sequence_with_prefetched(
    state: &AppState,
    db: &rusqlite::Connection,
    server_id: &str,
    prefetched: Option<(i64, Option<i64>, u64, Vec<Arc<Value>>)>,
) -> std::result::Result<Arc<crate::presentation::CachedPresentationSnapshot>, DomainStateError> {
    use crate::presentation::{join_presentation_snapshot_build, SnapshotBuild};
    let mut inputs = FullSnapshotInputs::read(state, db, server_id)?;
    if let Some(cached) = inputs.cached() {
        return Ok(cached);
    }
    // No key means a transaction or an in-memory database, whose rows nobody else can share.
    let turn = match db.path().filter(|_| inputs.cache_key.is_some()) {
        Some(db_path) => match join_presentation_snapshot_build(db_path, server_id) {
            SnapshotBuild::Shared(shared) => return Ok(shared),
            SnapshotBuild::Mine(turn) => {
                inputs = FullSnapshotInputs::read(state, db, server_id)?;
                if let Some(cached) = inputs.cached() {
                    return Ok(cached);
                }
                Some(turn)
            }
        },
        None => None,
    };
    let db_stamp = inputs
        .cache_key
        .as_ref()
        .map(|key| crate::presentation::DbFileStamp::read(key.db_path()));
    let sessions = match prefetched {
        Some((rev_before, Some(dv_before), changes_before, sessions))
            if rev_before == inputs.revision
                && read_db_data_version(db) == Some(dv_before)
                && db.total_changes() == changes_before =>
        {
            sessions
        }
        _ => DomainRepository::new(db, server_id).list_presentation_sessions_shared()?,
    };
    #[cfg(test)]
    if let Some(path) = db.path().filter(|path| !path.is_empty()) {
        let mut counts = full_snapshot_builds_by_db()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *counts.entry(path.to_string()).or_insert(0) += 1;
    }
    let prev_base = match (inputs.cache_key.as_ref(), &turn) {
        (Some(key), Some(_)) => crate::presentation::take_incremental_snapshot_base(key.db_path()),
        _ => None,
    };
    let (db_path, table_gens, overlays, workspaces_enabled) = match inputs.cache_key.as_ref() {
        Some(key) => (
            Some(key.db_path()),
            key.table_gens(),
            key.overlays_copy(),
            key.workspaces_enabled(),
        ),
        None => (
            None,
            crate::presentation::PresentationTableGens {
                sessions: 0,
                projects: 0,
                other_metadata: 0,
                notification_feed: 0,
                delayed_sends: 0,
                coordinators: 0,
                links: 0,
                chat_sidecars: 0,
            },
            crate::presentation::PresentationSnapshotOverlays::read(),
            crate::workspaces::workspaces_feature_enabled(),
        ),
    };
    let built = crate::presentation::build_presentation_snapshot_parts(
        crate::presentation::BuildSnapshotPartsInputs {
            state,
            db,
            server_id,
            revision: inputs.revision,
            auto_settle_after_days: inputs.auto_settle_after_days,
            sidebar_v2_selected: inputs.sidebar_v2_selected,
            sidebar_spaces_enabled: inputs.sidebar_spaces_enabled,
            workspaces_enabled,
            overlays,
            table_gens,
            any_pooled_write_gen: inputs.any_pooled_write_gen,
            db_path,
            db_stamp: db_stamp.clone(),
            sessions,
        },
        prev_base,
    )?;
    #[cfg(test)]
    if built.used_incremental {
        if let Some(path) = db.path().filter(|path| !path.is_empty()) {
            let mut counts = incremental_snapshot_hits_by_db()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *counts.entry(path.to_string()).or_insert(0) += 1;
        }
    }
    Ok(match (inputs.cache_key, db_stamp, &turn) {
        (Some(key), Some(db_stamp), Some(turn)) => {
            crate::presentation::put_cached_presentation_snapshot_parts(
                turn,
                key,
                inputs.any_pooled_write_gen,
                db_stamp,
                built.parts,
                built.next_base,
            )
        }
        _ => Arc::new(crate::presentation::CachedPresentationSnapshot::from_parts(
            built.parts,
        )),
    })
}

pub(crate) fn read_cached_full_presentation_snapshot_in_sequence(
    state: &AppState,
    db: &rusqlite::Connection,
    server_id: &str,
) -> std::result::Result<Arc<crate::presentation::CachedPresentationSnapshot>, DomainStateError> {
    read_cached_full_presentation_snapshot_in_sequence_with_prefetched(state, db, server_id, None)
}

pub(crate) fn warm_presentation_snapshot_cache(state: &AppState) {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return;
    };
    let _ = read_cached_full_presentation_snapshot_in_sequence(
        state,
        &db,
        state.metadata.server_id.as_str(),
    );
}

pub(crate) fn schedule_stale_activity_presentation_refresh(
    state: &AppState,
    session: &Value,
    _reason: &str,
) {
    let Some(project_id) = read_session_text(session, "projectId") else {
        return;
    };
    let Some(session_id) = read_session_text(session, "sessionId") else {
        return;
    };
    let key = format!("{project_id}/{session_id}");
    let delay_ms = session
        .get("runtimeSettings")
        .and_then(Value::as_object)
        .and_then(|settings| settings.get("agentActivity"))
        .and_then(|activity| {
            agent_activity_presentation_refresh_delay_ms(Some(activity), now_ms())
        });
    // GitHub #410: a session update made on a plain thread has no runtime, and `tokio::spawn` would panic there; the pending timer is kept, and when it fires it schedules again on the runtime.
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let Ok(mut timers) = state.stale_activity_timers.lock() else {
        return;
    };
    if let Some(handle) = timers.remove(&key) {
        handle.abort();
    }
    let Some(delay_ms) = delay_ms else {
        return;
    };
    /*
    CDXC:SessionStatus 2026-06-21-19:26:
    Rust event streams must match TypeScript gxserver's stale title-derived working refresh. zmx may not emit another terminal-title event after a spinner freezes, so schedule one presentation delta at the projection boundary without rewriting durable activity state or re-scheduling from the timer callback.

    CDXC:AgentScreenDetection 2026-07-29-12:00:
    The same timer also fires when an ongoing working stint crosses the
    meaningful-activity threshold, so recency sorting can promote a genuinely
    busy session even when no further hook or title event arrives; the
    combined deadline comes from agent_activity_presentation_refresh_delay_ms.
    */
    let state = state.clone();
    let timer_key = key.clone();
    let handle = runtime.spawn(async move {
        tokio::time::sleep(Duration::from_millis(delay_ms.max(0) as u64 + 25)).await;
        if let Ok(mut timers) = state.stale_activity_timers.lock() {
            timers.remove(&timer_key);
        }
        let Ok(db) = open_gxserver_database(&state.paths) else {
            return;
        };
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let _ =
            schedule_presentation_session_delta(&state, &db, &repository, &project_id, &session_id);
    });
    timers.insert(key, handle);
}

/// CDXC:StateSync 2026-10-23 WHY:
/// This startup pass hydrated every session row (about 148 MB for 10,900 rows) at the same moment as the other startup passes, which made gxserver's startup peak 300 to 650 MB. Only a running row can be observed, so the rows that are not closed are read in full and a closed row is visited by its ids alone, getting exactly what the full walk gave it: its observer, if any, stopped and its program status forgotten.
pub(crate) fn sync_zmx_title_observers_for_all_sessions(state: &AppState, reason: &str) {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let Ok(sessions) = repository.list_sessions_excluding_stopped(None) else {
        return;
    };
    let mut desired_keys = HashSet::new();
    for session in sessions {
        if let (Some(project_id), Some(session_id)) = (
            read_session_text(&session, "projectId"),
            read_session_text(&session, "sessionId"),
        ) {
            if is_zmx_title_observable_session(&session) {
                desired_keys.insert(session_observer_key(&project_id, &session_id));
            }
        }
        sync_zmx_title_observer_for_session(state, &session, reason);
    }
    let existing_keys = state
        .zmx_title_observers
        .lock()
        .map(|observers| observers.keys().cloned().collect::<Vec<_>>())
        .unwrap_or_default();
    for key in existing_keys {
        if !desired_keys.contains(&key) {
            stop_zmx_title_observer_by_key(state, &key, "session-no-longer-observable");
        }
    }
    // Clear any program-status entries for sessions that are stopped or no longer observable
    // directly from memory instead of scanning every stopped row in SQLite.
    crate::program_status::forget_program_status_except(&desired_keys);
}

pub(crate) fn sync_zmx_title_observer_for_session(state: &AppState, session: &Value, reason: &str) {
    let Some(project_id) = read_session_text(session, "projectId") else {
        return;
    };
    let Some(session_id) = read_session_text(session, "sessionId") else {
        return;
    };
    if !is_zmx_title_observable_session(session) {
        stop_zmx_title_observer(state, &project_id, &session_id, reason);
        return;
    }
    let Some(zmx_name) = read_session_text(session, "zmxName") else {
        return;
    };
    let key = session_observer_key(&project_id, &session_id);
    let Ok(mut observers) = state.zmx_title_observers.lock() else {
        return;
    };
    if let Some(existing) = observers.get(&key) {
        if existing.zmx_name == zmx_name && !existing.handle.is_finished() {
            return;
        }
    }
    // GitHub #410: `tokio::spawn` panics on a thread without a runtime (logged here 2026-11-02); the observer is kept and the next sync on a runtime thread replaces it.
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    if let Some(existing) = observers.remove(&key) {
        existing.handle.abort();
    }
    /*
    CDXC:SessionStatus 2026-06-21-22:23:
    Rust gxserver must own the same zmx title-observation loop as TypeScript gxserver. Native deliberately avoids forwarding every zmx title frame, so without `zmx watch-title` the Rust daemon can keep Codex sessions stuck in working after hooks miss Stop or title-derived spinner state needs to expire.
    */
    let state = state.clone();
    let handle = runtime.spawn(run_zmx_title_observer(
        state,
        project_id,
        session_id,
        zmx_name.clone(),
    ));
    observers.insert(key, ZmxTitleObserverTask { handle, zmx_name });
}

pub(crate) fn stop_zmx_title_observer(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    reason: &str,
) {
    stop_zmx_title_observer_by_key(state, &session_observer_key(project_id, session_id), reason);
}

pub(crate) fn stop_zmx_title_observer_by_key(state: &AppState, key: &str, _reason: &str) {
    if let Ok(mut observers) = state.zmx_title_observers.lock() {
        if let Some(existing) = observers.remove(key) {
            existing.handle.abort();
        }
    }
    if let Some((project_id, session_id)) = key.split_once('/') {
        crate::program_status::forget_program_status(project_id, session_id);
    }
}

pub(crate) fn stop_all_zmx_title_observers(state: &AppState) {
    if let Ok(mut observers) = state.zmx_title_observers.lock() {
        for (_, existing) in observers.drain() {
            existing.handle.abort();
        }
    }
}

pub(crate) const ZMX_TITLE_OBSERVER_HEALTHY_WATCH_DURATION: Duration = Duration::from_secs(5);

async fn handle_program_status_observation(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    program_status: crate::program_status::ProgramStatusLine,
) {
    // Off the async worker: ending a Claude turn can wait for its transcript
    // (program_status/command_turn.rs). Awaited, so frames stay in order.
    let (state, project_id, session_id) = (
        state.clone(),
        project_id.to_string(),
        session_id.to_string(),
    );
    let _ = tokio::task::spawn_blocking(move || {
        crate::program_status::ingest_program_status_line(
            &state,
            &project_id,
            &session_id,
            program_status,
        );
    })
    .await;
}

async fn handle_zmx_title_observation(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    title: &str,
) {
    crate::hookless_activity::observe_opencode_terminal_title(project_id, session_id, title);
    let obs_state = state.clone();
    let obs_project_id = project_id.to_string();
    let obs_session_id = session_id.to_string();
    let obs_title = title.to_string();
    let should_probe_identity = blocking_section(move || {
        ingest_zmx_title_observation(&obs_state, &obs_project_id, &obs_session_id, &obs_title)
    })
    .await;
    if should_probe_identity {
        /*
        CDXC:SessionIdentity 2026-08-16:
        A terminal-button row starts without agent identity.
        Supported CLIs announce themselves through the zmx
        title stream that gxserver already watches; use that
        event to run one targeted foreground-process repair
        off the async worker. This avoids a permanent `ps`
        poll while still publishing the canonical identity
        delta as soon as Codex (or another recognized CLI)
        starts in an existing terminal.
        */
        let probe_state = state.clone();
        let probe_project_id = project_id.to_string();
        let probe_session_id = session_id.to_string();
        let _ = tokio::task::spawn_blocking(move || {
            sync_title_signaled_zmx_process_identity(
                &probe_state,
                &probe_project_id,
                &probe_session_id,
            )
        })
        .await;
    }
}

#[cfg(unix)]
pub(crate) async fn run_zmx_title_observer(
    state: AppState,
    project_id: String,
    session_id: String,
    zmx_name: String,
) {
    use crate::zmx::ipc_frame::{
        parse_zmx_ipc_header, zmx_ipc_header, ZMX_IPC_HEADER_BYTES, ZMX_IPC_INFO_BYTES,
        ZMX_IPC_TAG_INFO, ZMX_IPC_TAG_PROGRAM_STATUS, ZMX_IPC_TAG_PROGRAM_STATUS_SUBSCRIBE,
        ZMX_IPC_TAG_TITLE_OBSERVED, ZMX_IPC_TAG_TITLE_SUBSCRIBE,
    };
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    let mut subscribe_packet = [0_u8; ZMX_IPC_HEADER_BYTES * 3];
    subscribe_packet[0..ZMX_IPC_HEADER_BYTES]
        .copy_from_slice(&zmx_ipc_header(ZMX_IPC_TAG_TITLE_SUBSCRIBE, 0));
    subscribe_packet[ZMX_IPC_HEADER_BYTES..ZMX_IPC_HEADER_BYTES * 2]
        .copy_from_slice(&zmx_ipc_header(ZMX_IPC_TAG_PROGRAM_STATUS_SUBSCRIBE, 0));
    subscribe_packet[ZMX_IPC_HEADER_BYTES * 2..ZMX_IPC_HEADER_BYTES * 3]
        .copy_from_slice(&zmx_ipc_header(ZMX_IPC_TAG_INFO, 0));

    let mut failure_count = 0usize;
    let mut header = [0_u8; ZMX_IPC_HEADER_BYTES];
    let mut payload = Vec::new();
    loop {
        let socket_path = crate::zmx::zmx_session_socket_path(&zmx_name);
        let mut stream = match tokio::net::UnixStream::connect(&socket_path).await {
            Ok(stream) => stream,
            Err(_) => {
                failure_count += 1;
                delay_zmx_title_observer_retry(failure_count).await;
                continue;
            }
        };
        if stream.write_all(&subscribe_packet).await.is_err() {
            failure_count += 1;
            delay_zmx_title_observer_retry(failure_count).await;
            continue;
        }
        let watch_started_at = Instant::now();
        let mut observed_output = false;
        let mut program_status_known = false;
        loop {
            if stream.read_exact(&mut header).await.is_err() {
                break;
            }
            let Ok((tag, payload_len)) = parse_zmx_ipc_header(&header) else {
                break;
            };
            payload.resize(payload_len, 0);
            if payload_len > 0 && stream.read_exact(&mut payload).await.is_err() {
                break;
            }
            match tag {
                ZMX_IPC_TAG_TITLE_OBSERVED => {
                    observed_output = true;
                    if let Ok(raw) = std::str::from_utf8(&payload) {
                        let title = raw.trim();
                        if !title.is_empty() {
                            handle_zmx_title_observation(&state, &project_id, &session_id, title)
                                .await;
                        }
                    }
                }
                ZMX_IPC_TAG_PROGRAM_STATUS => {
                    observed_output = true;
                    program_status_known = true;
                    if let Some(program_status) =
                        crate::program_status::parse_program_status_payload(&payload)
                    {
                        handle_program_status_observation(
                            &state,
                            &project_id,
                            &session_id,
                            program_status,
                        )
                        .await;
                    }
                }
                ZMX_IPC_TAG_INFO => {
                    if payload.len() != ZMX_IPC_INFO_BYTES {
                        break;
                    }
                    if !program_status_known {
                        observed_output = true;
                        program_status_known = true;
                        handle_program_status_observation(
                            &state,
                            &project_id,
                            &session_id,
                            crate::program_status::ProgramStatusLine::Unsupported,
                        )
                        .await;
                    }
                }
                _ => {}
            }
        }
        // Release oversized scratch buffers between reconnects.
        if payload.capacity() > 4096 {
            payload = Vec::new();
        }
        // The daemon is gone or the watch broke; a new watch starts from the
        // daemon's own snapshot.
        crate::program_status::end_program_status_watch(&state, &project_id, &session_id);
        if observed_output
            || watch_started_at.elapsed() >= ZMX_TITLE_OBSERVER_HEALTHY_WATCH_DURATION
        {
            failure_count = 0;
        }
        failure_count += 1;
        delay_zmx_title_observer_retry(failure_count).await;
    }
}

#[cfg(not(unix))]
pub(crate) async fn run_zmx_title_observer(
    state: AppState,
    project_id: String,
    session_id: String,
    zmx_name: String,
) {
    let mut failure_count = 0usize;
    loop {
        let zmx = match crate::toolchain::require_bundled_zmx() {
            Ok(zmx) => zmx,
            Err(_) => {
                failure_count += 1;
                delay_zmx_title_observer_retry(failure_count).await;
                continue;
            }
        };
        let mut command = Command::new(&zmx.executable_path);
        crate::platform::process::NoConsoleWindow::no_console_window(&mut command);
        /*
        CDXC:SessionTitles 2026-09-28 WHY:
        wmx finds a session's endpoint under WMX_DIR, which every other wmx call gets from scripts_windows. Spawned without it, watch-title exited at once, so no native Windows session ever took its agent's terminal title (Claude sessions stayed "Claude Session") or its title-derived status.
        */
        #[cfg(windows)]
        command.env("WMX_DIR", crate::zmx::session_directory());
        let mut child = match command
            .args(["watch-title", zmx_name.as_str()])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()
        {
            Ok(child) => child,
            Err(_) => {
                failure_count += 1;
                delay_zmx_title_observer_retry(failure_count).await;
                continue;
            }
        };
        if let Some(pid) = child.id() {
            crate::platform::process::end_with_server(pid);
        }
        let Some(stdout) = child.stdout.take() else {
            return;
        };
        /*
        watch-title spawns successfully even when the zmx session no longer
        exists, then exits immediately with no output. A spawn therefore does
        not prove a healthy watch: reset the retry ladder only after the watch
        produced output or stayed alive for a while, so dead sessions back off
        instead of respawning several times per second forever.
        */
        let watch_started_at = Instant::now();
        let mut observed_output = false;
        let mut lines = BufReader::new(stdout).lines();
        loop {
            match lines.next_line().await {
                Ok(Some(line)) => {
                    observed_output = true;
                    if let Some(program_status) =
                        crate::program_status::parse_program_status_line(&line)
                    {
                        handle_program_status_observation(
                            &state,
                            &project_id,
                            &session_id,
                            program_status,
                        )
                        .await;
                        continue;
                    }
                    if let Some(title) = parse_zmx_title_line(&line) {
                        handle_zmx_title_observation(&state, &project_id, &session_id, &title)
                            .await;
                    }
                }
                Ok(None) => break,
                Err(_) => break,
            }
        }
        let status = child.wait().await.ok();
        // The daemon is gone or the watch broke; a new watch starts from the
        // daemon's own snapshot.
        crate::program_status::end_program_status_watch(&state, &project_id, &session_id);
        if zmx_title_watcher_failed_to_load(status) {
            failure_count = ZMX_TITLE_OBSERVER_RETRY_DELAYS_MS.len();
        } else {
            if observed_output
                || watch_started_at.elapsed() >= ZMX_TITLE_OBSERVER_HEALTHY_WATCH_DURATION
            {
                failure_count = 0;
            }
            failure_count += 1;
        }
        delay_zmx_title_observer_retry(failure_count).await;
    }
}

const ZMX_TITLE_OBSERVER_RETRY_DELAYS_MS: [u64; 6] = [250, 500, 1_000, 2_000, 5_000, 60_000];

/// CDXC:SessionTitles 2026-10-06 WHY:
/// While Windows shuts down, every watcher exits and its replacement can no longer load (0xc0000142, user32 cannot reach the closing desktop). That is not a watch that ended, so the 250 ms retry ladder only kept starting processes that could not run. A watcher Windows could not load waits the longest retry delay instead.
#[cfg_attr(unix, allow(dead_code))]
fn zmx_title_watcher_failed_to_load(status: Option<std::process::ExitStatus>) -> bool {
    const LOADER_FAILURES: [u32; 5] = [
        0xC000_0142, // STATUS_DLL_INIT_FAILED
        0xC000_0135, // STATUS_DLL_NOT_FOUND
        0xC000_0139, // STATUS_ENTRYPOINT_NOT_FOUND
        0xC000_007B, // STATUS_INVALID_IMAGE_FORMAT
        0xC000_0145, // STATUS_APP_INIT_FAILURE
    ];
    cfg!(windows)
        && status
            .and_then(|status| status.code())
            .is_some_and(|code| LOADER_FAILURES.contains(&(code as u32)))
}

pub(crate) async fn delay_zmx_title_observer_retry(failure_count: usize) {
    /*
    The observer owns its session until sync stops it, so it must never exit
    on failures: a finished task handle makes every presentation delta respawn
    a fresh fast-retry cycle for the same dead session. Cap the backoff and
    keep waiting instead.
    */
    let delay_index = failure_count
        .saturating_sub(1)
        .min(ZMX_TITLE_OBSERVER_RETRY_DELAYS_MS.len() - 1);
    tokio::time::sleep(Duration::from_millis(
        ZMX_TITLE_OBSERVER_RETRY_DELAYS_MS[delay_index],
    ))
    .await;
}

pub(crate) fn ingest_zmx_title_observation(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    title: &str,
) -> bool {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return false;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let should_probe_identity = terminal_title_indicates_agent_identity(title)
        && repository
            .get_session(project_id, session_id)
            .ok()
            .flatten()
            .as_ref()
            .is_some_and(should_probe_title_signaled_zmx_process_identity);
    let mut params = Map::new();
    params.insert("projectId".to_string(), json!(project_id));
    params.insert("rawTitle".to_string(), json!(title));
    params.insert("sessionId".to_string(), json!(session_id));
    params.insert("sessionPersistenceProvider".to_string(), json!("zmx"));
    let Ok(output) = dispatch_agent_endpoint_with_presence(
        &repository,
        &db,
        &state.paths.home_dir,
        "/api/ingestTerminalTitleEvent",
        &params,
        None,
        Some(&state.client_presence),
    ) else {
        return false;
    };
    if let Some((project_id, session_id)) = output.presentation_session {
        let _ =
            schedule_presentation_session_delta(state, &db, &repository, &project_id, &session_id);
        if let Ok(Some(session)) = repository.get_session(&project_id, &session_id) {
            schedule_stale_activity_presentation_refresh(
                state,
                &session,
                "terminal-title-stale-activity",
            );
        }
    }
    should_probe_identity
}

pub(crate) fn is_zmx_title_observable_session(session: &Value) -> bool {
    let kind = read_session_text(session, "kind");
    let lifecycle = read_session_text(session, "lifecycleState");
    let provider_state = session
        .get("providerState")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let provider_lifecycle = provider_state
        .get("lifecycleState")
        .and_then(Value::as_str)
        .map(str::trim);
    let provider_text = provider_state
        .get("provider")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| read_runtime_text(session, "sessionPersistenceProvider"));
    matches!(kind.as_deref(), Some("terminal" | "agent"))
        && lifecycle.as_deref() == Some("running")
        && provider_lifecycle == Some("exists")
        && matches!(provider_text.as_deref(), None | Some("zmx"))
        && read_session_text(session, "zmxName").is_some()
}

pub(crate) fn parse_zmx_title_line(line: &str) -> Option<String> {
    serde_json::from_str::<Value>(line).ok().and_then(|value| {
        value
            .get("title")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|title| !title.is_empty())
            .map(str::to_string)
    })
}

pub(crate) fn session_observer_key(project_id: &str, session_id: &str) -> String {
    format!("{project_id}/{session_id}")
}
