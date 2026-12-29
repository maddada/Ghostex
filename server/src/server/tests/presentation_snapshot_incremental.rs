//! Deterministic parity and regression tests for incremental presentation snapshot builds.
//!
//! Every test compares all views of the cached/incremental snapshot (`snapshot(false)`,
//! `snapshot(true)`, `http_icon_refs_snapshot()`, all 6 `(slim, IconViewMode)` `SnapshotPartsView`
//! JSON outputs, `FilteredSnapshotPartsView` for `onlySessions`, and `ws_event` inline +
//! `iconRefs=1` wire text) against a fresh uncached `build_snapshot` pass, stripping only the
//! volatile `generatedAt` timestamp.

use std::sync::Arc;

use rusqlite::{params, Connection};
use serde_json::{json, Value};

use super::*;
use crate::paths::get_gxserver_paths;
use crate::presentation::{
    increment_presentation_revision, read_presentation_revision, IconViewMode,
};
use crate::project_icon::{
    forget_cached_project_icon_for_test, set_cached_project_icon_for_test, ProjectIcon,
};
use crate::secret_requests::{NewSecretRequest, SecretAnswer};
use crate::server::route_http::slim_payloads::{slim_presentation_snapshot, FilteredSnapshotView};
use crate::session_git_status::{
    set_cached_session_git_status_for_test, PullRequestState, SessionGitStatus, SessionPullRequest,
};
use crate::storage::open_gxserver_database;

fn lock_module_tests() -> tokio::sync::MutexGuard<'static, ()> {
    super::presentation_overlay_test_lock().blocking_lock()
}

struct ProjectIconGuard {
    paths: Vec<String>,
}

impl Drop for ProjectIconGuard {
    fn drop(&mut self) {
        for path in &self.paths {
            forget_cached_project_icon_for_test(path);
        }
    }
}

struct SessionGitStatusGuard {
    cwds: Vec<String>,
}

impl Drop for SessionGitStatusGuard {
    fn drop(&mut self) {
        for cwd in &self.cwds {
            set_cached_session_git_status_for_test(cwd, None);
        }
    }
}

struct SecretGuard {
    ids: Vec<String>,
}

impl Drop for SecretGuard {
    fn drop(&mut self) {
        for id in &self.ids {
            let _ = crate::secret_requests::cancel(id);
        }
    }
}

struct StuckGuard {
    keys: Vec<(String, String)>,
}

impl Drop for StuckGuard {
    fn drop(&mut self) {
        for (pid, sid) in &self.keys {
            crate::coordinators::set_session_quiet_for_test(
                crate::coordinators::QuietOwner::Sessions,
                (pid.clone(), sid.clone()),
                None,
            );
        }
    }
}

struct CloseAfterDoneGuard {
    key: (String, String),
}

impl Drop for CloseAfterDoneGuard {
    fn drop(&mut self) {
        let _ = crate::close_after_done::step(&self.key, false, 1_700_000_002_000);
    }
}

fn strip_volatile(mut value: Value) -> Value {
    if let Some(obj) = value.as_object_mut() {
        obj.remove("generatedAt");
        if let Some(snapshot) = obj.get_mut("snapshot").and_then(Value::as_object_mut) {
            snapshot.remove("generatedAt");
        }
        if let Some(sessions) = obj.get_mut("sessions").and_then(Value::as_array_mut) {
            for session in sessions.iter_mut().filter_map(Value::as_object_mut) {
                // `delayedSendRemainingMs` / `delayedSendRemainingLabel` tick with Utc::now().
                if session.contains_key("delayedSendDeadlineAt") {
                    session.remove("delayedSendRemainingMs");
                    session.remove("delayedSendRemainingLabel");
                }
            }
        }
    }
    value
}

fn fresh_reference_snapshot(state: &AppState, db: &Connection) -> Value {
    let server_id = state.metadata.server_id.as_str();
    let revision = read_presentation_revision(db).expect("revision");
    let repository = DomainRepository::new(db, server_id);
    let sessions = repository
        .list_presentation_sessions()
        .expect("list_presentation_sessions");
    let mut snap = build_snapshot(
        state,
        db,
        server_id,
        sessions,
        crate::session_lifecycle::read_sweep_auto_settle_after_days(&state.paths),
        crate::session_lifecycle::read_sidebar_v2_selected(&state.paths),
        crate::sidebar_spaces::read_sidebar_spaces_enabled(&state.paths),
    )
    .expect("fresh build_snapshot");
    snap["revision"] = json!(revision);
    snap
}

fn assert_all_views_parity(
    state: &AppState,
    db: &Connection,
    cached: &crate::presentation::CachedPresentationSnapshot,
    filter_keys: &[(String, String)],
    context: &str,
) {
    let expected_full = fresh_reference_snapshot(state, db);
    let expected_refs_only = strip_snapshot_icons_to_refs(&expected_full);
    let expected_refs_map = deduplicate_snapshot_icons(&expected_full);

    // 1. Cached Arc<Value> materializations
    assert_eq!(
        strip_volatile((*cached.snapshot(false)).clone()),
        strip_volatile(expected_full.clone()),
        "{context}: snapshot(false) mismatch"
    );
    assert_eq!(
        strip_volatile((*cached.snapshot(true)).clone()),
        strip_volatile(expected_refs_map.clone()),
        "{context}: snapshot(true) mismatch"
    );
    assert_eq!(
        strip_volatile((*cached.http_icon_refs_snapshot()).clone()),
        strip_volatile(expected_refs_only.clone()),
        "{context}: http_icon_refs_snapshot() mismatch"
    );

    // 2. All 6 HTTP SnapshotPartsView streaming serialization modes
    let mode_expectations = [
        (false, IconViewMode::Inline, expected_full.clone()),
        (false, IconViewMode::RefsOnly, expected_refs_only.clone()),
        (false, IconViewMode::RefsWithMap, expected_refs_map.clone()),
        (true, IconViewMode::Inline, {
            let mut wrapped = json!({ "snapshot": expected_full.clone() });
            slim_presentation_snapshot(&mut wrapped, true, false);
            wrapped["snapshot"].clone()
        }),
        (true, IconViewMode::RefsOnly, {
            let mut wrapped = json!({ "snapshot": expected_full.clone() });
            slim_presentation_snapshot(&mut wrapped, true, true);
            wrapped["snapshot"].clone()
        }),
        (true, IconViewMode::RefsWithMap, {
            let mut wrapped = json!({ "snapshot": expected_refs_map.clone() });
            slim_presentation_snapshot(&mut wrapped, true, false);
            wrapped["snapshot"].clone()
        }),
    ];
    for (slim, icon_mode, expected) in mode_expectations {
        let view = cached
            .http_view(slim, icon_mode)
            .expect("CachedPresentationSnapshot should be backed by SnapshotParts");
        let serialized: Value =
            serde_json::from_str(&serde_json::to_string(&view).expect("serialize parts view"))
                .expect("parse parts view json");
        assert_eq!(
            strip_volatile(serialized),
            strip_volatile(expected),
            "{context}: http_view(slim={slim}, icon_mode={icon_mode:?}) mismatch"
        );
    }

    // 3. FilteredSnapshotPartsView (`onlySessions` with `!sessionsOnly`)
    if !filter_keys.is_empty() {
        for (slim, icon_mode, base_expected) in [
            (false, IconViewMode::Inline, expected_full.clone()),
            (true, IconViewMode::Inline, expected_full.clone()),
            (false, IconViewMode::RefsOnly, expected_refs_only.clone()),
            (true, IconViewMode::RefsOnly, expected_refs_only.clone()),
        ] {
            let expected_filtered =
                FilteredSnapshotView::try_new(Arc::new(base_expected), filter_keys, slim);
            let actual_filtered = cached.try_filtered_http_view(filter_keys, slim, icon_mode);
            assert_eq!(
                actual_filtered.is_some(),
                expected_filtered.is_some(),
                "{context}: filtered presence mismatch (slim={slim}, icon_mode={icon_mode:?})"
            );
            if let (Some(actual), Some(expected)) = (actual_filtered, expected_filtered) {
                let actual_val: Value =
                    serde_json::from_str(&serde_json::to_string(&actual).expect("actual filtered"))
                        .expect("parse actual filtered");
                let expected_val: Value = serde_json::from_str(
                    &serde_json::to_string(&expected).expect("expected filtered"),
                )
                .expect("parse expected filtered");
                assert_eq!(
                    strip_volatile(actual_val),
                    strip_volatile(expected_val),
                    "{context}: FilteredSnapshotPartsView mismatch (slim={slim}, icon_mode={icon_mode:?})"
                );
            }
        }
    }

    // 4. WebSocket `presentationSnapshot` frames (inline & iconRefs=1, with and without clientId)
    for icon_refs in [false, true] {
        for client_id in [None, Some("client-parity-1")] {
            let event = cached.ws_event(&state.metadata.server_id, client_id, icon_refs);
            let text = event.text();
            assert!(
                text.ends_with('\n'),
                "{context}: ws_event text must end in newline"
            );
            let parsed: Value = serde_json::from_str(text.trim_end()).expect("parse ws_event");
            let expected_snap = if icon_refs {
                expected_refs_map.clone()
            } else {
                expected_full.clone()
            };
            assert_eq!(parsed["type"], json!("presentationSnapshot"));
            assert_eq!(parsed["serverId"], json!(state.metadata.server_id));
            assert_eq!(parsed["revision"], expected_full["revision"]);
            assert_eq!(
                parsed.get("clientId").and_then(Value::as_str),
                client_id,
                "{context}: ws clientId mismatch"
            );
            assert_eq!(
                strip_volatile(parsed["snapshot"].clone()),
                strip_volatile(expected_snap),
                "{context}: ws_event(icon_refs={icon_refs}, client_id={client_id:?}) mismatch"
            );
        }
    }
}

struct Fixture {
    _temp: tempfile::TempDir,
    state: Arc<AppState>,
    db_path: String,
    p1: String,
    p2: String,
    p3: String,
    p1_dir: String,
    p2_dir: String,
    p3_dir: String,
    s1: String,
    s2: String,
    s3: String,
}

fn setup_fixture(tag: &str) -> Fixture {
    let temp = tempfile::tempdir().expect("tempdir");
    let p1_dir = temp.path().join("alpha");
    let p2_dir = temp.path().join("beta");
    let p3_dir = temp.path().join("gamma");
    std::fs::create_dir_all(&p1_dir).expect("alpha dir");
    std::fs::create_dir_all(&p2_dir).expect("beta dir");
    std::fs::create_dir_all(&p3_dir).expect("gamma dir");
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let state = test_app_state(paths);
    let p1 = format!("P1-{tag}");
    let p2 = format!("P2-{tag}");
    let p3 = format!("P3-{tag}");
    let s1 = format!("S1-{tag}");
    let s2 = format!("S2-{tag}");
    let s3 = format!("S3-{tag}");

    let db_path = {
        let db = open_gxserver_database(&state.paths).expect("open db");
        let db_path = db.path().expect("db path").to_string();
        for (pid, name, dir, pinned) in [
            (&p1, "Alpha", &p1_dir, 1),
            (&p2, "Beta", &p2_dir, 0),
            (&p3, "Gamma", &p3_dir, 0),
        ] {
            db.execute(
                "INSERT INTO projects (projectId, name, path, isPinned, createdAt, updatedAt) \
                 VALUES (?1, ?2, ?3, ?4, '2026-12-28T00:00:00.000Z', '2026-12-28T00:00:00.000Z')",
                params![pid, name, dir.to_string_lossy().as_ref(), pinned],
            )
            .expect("insert project");
        }
        insert_session(
            &db,
            &p1,
            &s1,
            "Alpha One",
            "running",
            &p1_dir.to_string_lossy(),
            json!({
                "agentSessionId": format!("conv-{s1}"),
                "agentActivity": {
                    "activity": "attention",
                    "attentionSource": "turnComplete",
                    "attentionEventId": format!("attn-{s1}-1"),
                    "lastChangedAt": "2026-12-28T00:00:00.000Z",
                }
            }),
            "2026-12-28T00:01:00.000Z",
        );
        insert_session(
            &db,
            &p1,
            &s2,
            "Alpha Two",
            "running",
            &p1_dir.to_string_lossy(),
            json!({
                "agentSessionId": format!("conv-{s2}"),
                "agentActivity": {
                    "activity": "idle",
                    "lastChangedAt": "2026-12-28T00:00:00.000Z",
                }
            }),
            "2026-12-28T00:02:00.000Z",
        );
        insert_session(
            &db,
            &p2,
            &s3,
            "Beta One",
            "sleeping",
            &p2_dir.to_string_lossy(),
            json!({
                "agentSessionId": format!("conv-{s3}"),
                "agentActivity": {
                    "activity": "idle",
                    "lastChangedAt": "2026-12-28T00:00:00.000Z",
                }
            }),
            "2026-12-28T00:03:00.000Z",
        );
        db_path
    };

    Fixture {
        _temp: temp,
        state,
        db_path,
        p1,
        p2,
        p3,
        p1_dir: p1_dir.to_string_lossy().to_string(),
        p2_dir: p2_dir.to_string_lossy().to_string(),
        p3_dir: p3_dir.to_string_lossy().to_string(),
        s1,
        s2,
        s3,
    }
}

#[allow(clippy::too_many_arguments)]
fn insert_session(
    db: &Connection,
    pid: &str,
    sid: &str,
    title: &str,
    lifecycle: &str,
    cwd: &str,
    runtime_settings: Value,
    last_active_at: &str,
) {
    let provider = if lifecycle == "running" {
        "{\"lifecycleState\":\"exists\",\"provider\":\"zmx\"}"
    } else {
        "{\"lifecycleState\":\"missing\",\"provider\":\"zmx\"}"
    };
    db.execute(
        "INSERT INTO sessions (projectId, sessionId, kind, title, lifecycleState, \
         providerStateJson, zmxName, cwd, agentId, launchSettingsJson, runtimeSettingsJson, \
         createdAt, updatedAt, lastActiveAt) \
         VALUES (?1, ?2, 'agent', ?3, ?4, ?5, ?6, ?7, 'claude', '{}', ?8, \
         '2026-12-28T00:00:00.000Z', ?9, ?9)",
        params![
            pid,
            sid,
            title,
            lifecycle,
            provider,
            format!("S9t-{pid}-{sid}"),
            cwd,
            runtime_settings.to_string(),
            last_active_at,
        ],
    )
    .expect("insert session");
}

fn read_cached(state: &AppState) -> Arc<crate::presentation::CachedPresentationSnapshot> {
    let db = open_gxserver_database(&state.paths).expect("open db");
    read_cached_full_presentation_snapshot_in_sequence(
        state,
        &db,
        state.metadata.server_id.as_str(),
    )
    .expect("read cached snapshot")
}

#[test]
fn incremental_single_session_updates_match_fresh_build_across_all_views() {
    let _guard = lock_module_tests();
    let fx = setup_fixture("single-session");
    let _icon_guard = ProjectIconGuard {
        paths: vec![fx.p1_dir.clone()],
    };
    set_cached_project_icon_for_test(
        &fx.p1_dir,
        Some(ProjectIcon {
            data_url: "data:image/svg+xml;base64,PHN2Zy8+".to_string(),
            content_hash: 101,
            source_relative_path: "favicon.svg".to_string(),
        }),
    );

    let filter = vec![
        (fx.p1.clone(), fx.s1.clone()),
        (fx.p2.clone(), fx.s3.clone()),
    ];

    // Cold build primes IncrementalSnapshotBase.
    let cold = read_cached(&fx.state);
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        assert_all_views_parity(&fx.state, &db, &cold, &filter, "initial cold");
    }

    // 1. Single-session title update -> MUST hit incremental path and match fresh build.
    let hits_before = incremental_snapshot_hit_count_for_db(&fx.db_path);
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        let repo = DomainRepository::new(&db, &fx.state.metadata.server_id);
        let mut params = serde_json::Map::new();
        params.insert("projectId".into(), json!(fx.p1));
        params.insert("sessionId".into(), json!(fx.s1));
        params.insert("title".into(), json!("Renamed Alpha One"));
        repo.update_session(&params).expect("update title");
        increment_presentation_revision(&db).expect("bump rev");
    }
    let after_title = read_cached(&fx.state);
    assert_eq!(
        incremental_snapshot_hit_count_for_db(&fx.db_path),
        hits_before + 1,
        "single-session title update must use incremental snapshot rebuild"
    );
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        assert_all_views_parity(&fx.state, &db, &after_title, &filter, "after title update");
    }

    // 2. Activity transition (attention -> working -> idle), pin, favorite, tag, settle, snooze.
    for (step, activity_val, is_pinned, is_fav, tag, settled_at, snoozed_until) in [
        (
            "working+pinned",
            json!({
                "activity": "working",
                "workingSource": "explicit",
                "workingStartedAt": "2026-12-28T01:00:00.000Z",
                "lastChangedAt": "2026-12-28T01:00:00.000Z",
            }),
            1,
            0,
            Some("in-progress"),
            None,
            None,
        ),
        (
            "idle+favorite+settled",
            json!({
                "activity": "idle",
                "lastChangedAt": "2026-12-28T01:05:00.000Z",
            }),
            0,
            1,
            None,
            Some("2026-12-28T01:05:00.000Z"),
            None,
        ),
        (
            "snoozed",
            json!({
                "activity": "idle",
                "lastChangedAt": "2026-12-28T01:06:00.000Z",
            }),
            0,
            0,
            None,
            None,
            Some("2099-01-01T00:00:00.000Z"),
        ),
    ] {
        let hits = incremental_snapshot_hit_count_for_db(&fx.db_path);
        {
            let db = open_gxserver_database(&fx.state.paths).expect("open db");
            db.execute(
                "UPDATE sessions SET isPinned = ?1, isFavorite = ?2, sessionTag = ?3, \
                 settledAt = ?4, snoozedUntil = ?5, runtimeSettingsJson = ?6, \
                 updatedAt = '2026-12-28T02:00:00.000Z', lastActiveAt = '2026-12-28T02:00:00.000Z' \
                 WHERE projectId = ?7 AND sessionId = ?8",
                params![
                    is_pinned,
                    is_fav,
                    tag,
                    settled_at,
                    snoozed_until,
                    json!({
                        "agentSessionId": format!("conv-{}", fx.s2),
                        "agentActivity": activity_val,
                    })
                    .to_string(),
                    fx.p1,
                    fx.s2,
                ],
            )
            .expect("update session state");
            increment_presentation_revision(&db).expect("bump rev");
        }
        let snap = read_cached(&fx.state);
        assert_eq!(
            incremental_snapshot_hit_count_for_db(&fx.db_path),
            hits + 1,
            "{step}: expected incremental hit"
        );
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        assert_all_views_parity(&fx.state, &db, &snap, &filter, step);
    }
}

#[test]
fn incremental_session_lifecycle_fork_move_and_stopped_cap_match_fresh_build() {
    let _guard = lock_module_tests();
    let fx = setup_fixture("lifecycle");
    let _ = read_cached(&fx.state);

    // 1. Create a new session forked from S1 (changes S1's forkBranchCount / forkFamilySessionIds!).
    let s_fork = format!("SF-{}", fx.s1);
    let hits = incremental_snapshot_hit_count_for_db(&fx.db_path);
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        db.execute(
            "INSERT INTO sessions (projectId, sessionId, kind, title, lifecycleState, \
             providerStateJson, zmxName, cwd, agentId, restoredFromSessionId, launchSettingsJson, \
             runtimeSettingsJson, createdAt, updatedAt, lastActiveAt) \
             VALUES (?1, ?2, 'agent', 'Fork Child', 'running', \
             '{\"lifecycleState\":\"exists\",\"provider\":\"zmx\"}', ?3, ?4, 'claude', ?5, \
             ?6, ?7, '2026-12-28T03:00:00.000Z', '2026-12-28T03:00:00.000Z', '2026-12-28T03:00:00.000Z')",
            params![
                fx.p1,
                s_fork,
                format!("S9t-{}-{s_fork}", fx.p1),
                fx.p1_dir,
                fx.s1,
                json!({ "forkedFromSessionId": fx.s1 }).to_string(),
                json!({ "forkedFromSessionId": fx.s1 }).to_string(),
            ],
        )
        .expect("insert forked session");
        increment_presentation_revision(&db).expect("bump rev");
    }
    let after_fork = read_cached(&fx.state);
    assert_eq!(
        incremental_snapshot_hit_count_for_db(&fx.db_path),
        hits + 1,
        "fork create must hit incremental path"
    );
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        assert_all_views_parity(&fx.state, &db, &after_fork, &[], "after fork create");
    }

    // 2. Close S2 (running -> stopped without pin -> drops from presentation).
    let hits = incremental_snapshot_hit_count_for_db(&fx.db_path);
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        db.execute(
            "UPDATE sessions SET lifecycleState = 'stopped', \
             providerStateJson = '{\"lifecycleState\":\"missing\",\"provider\":\"zmx\"}' \
             WHERE projectId = ?1 AND sessionId = ?2",
            params![fx.p1, fx.s2],
        )
        .expect("close S2");
        increment_presentation_revision(&db).expect("bump rev");
    }
    let after_close = read_cached(&fx.state);
    assert_eq!(
        incremental_snapshot_hit_count_for_db(&fx.db_path),
        hits + 1,
        "session close must hit incremental path"
    );
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        assert_all_views_parity(&fx.state, &db, &after_close, &[], "after close");
    }

    // 3. >20 pinned stopped sessions cap boundary in P3: insert 21, then add a newer 22nd.
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        for idx in 0..21 {
            let sid = format!("SP-{idx:02}");
            let ts = format!("2026-12-28T04:{idx:02}:00.000Z");
            db.execute(
                "INSERT INTO sessions (projectId, sessionId, kind, title, lifecycleState, \
                 providerStateJson, zmxName, cwd, agentId, isPinned, launchSettingsJson, \
                 runtimeSettingsJson, createdAt, updatedAt, lastActiveAt) \
                 VALUES (?1, ?2, 'agent', ?3, 'stopped', \
                 '{\"lifecycleState\":\"missing\",\"provider\":\"zmx\"}', ?4, ?5, 'claude', 1, \
                 '{}', '{}', ?6, ?6, ?6)",
                params![
                    fx.p3,
                    sid,
                    format!("Pinned Stopped {idx}"),
                    format!("S9t-{}-{sid}", fx.p3),
                    fx.p3_dir,
                    ts,
                ],
            )
            .expect("insert pinned stopped");
        }
        increment_presentation_revision(&db).expect("bump rev");
    }
    let cap_21 = read_cached(&fx.state);
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        assert_all_views_parity(&fx.state, &db, &cap_21, &[], "21 pinned stopped");
    }
    let hits = incremental_snapshot_hit_count_for_db(&fx.db_path);
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        db.execute(
            "INSERT INTO sessions (projectId, sessionId, kind, title, lifecycleState, \
             providerStateJson, zmxName, cwd, agentId, isPinned, launchSettingsJson, \
             runtimeSettingsJson, createdAt, updatedAt, lastActiveAt) \
             VALUES (?1, 'SP-21', 'agent', 'Pinned Stopped 21', 'stopped', \
             '{\"lifecycleState\":\"missing\",\"provider\":\"zmx\"}', ?2, ?3, 'claude', 1, \
             '{}', '{}', '2026-12-28T05:00:00.000Z', '2026-12-28T05:00:00.000Z', '2026-12-28T05:00:00.000Z')",
            params![fx.p3, format!("S9t-{}-SP-21", fx.p3), fx.p3_dir],
        )
        .expect("insert 22nd pinned stopped");
        increment_presentation_revision(&db).expect("bump rev");
    }
    let cap_22 = read_cached(&fx.state);
    assert_eq!(
        incremental_snapshot_hit_count_for_db(&fx.db_path),
        hits + 1,
        "22nd pinned stopped must hit incremental path"
    );
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        assert_all_views_parity(&fx.state, &db, &cap_22, &[], "22 pinned stopped cap");
    }

    // 4. Move s_fork from P1 to P2 + delete S3.
    let hits = incremental_snapshot_hit_count_for_db(&fx.db_path);
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        db.execute(
            "UPDATE sessions SET projectId = ?1, cwd = ?2 WHERE projectId = ?3 AND sessionId = ?4",
            params![fx.p2, fx.p2_dir, fx.p1, s_fork],
        )
        .expect("move session project");
        db.execute(
            "DELETE FROM sessions WHERE projectId = ?1 AND sessionId = ?2",
            params![fx.p2, fx.s3],
        )
        .expect("delete S3");
        increment_presentation_revision(&db).expect("bump rev");
    }
    let after_move_del = read_cached(&fx.state);
    assert_eq!(
        incremental_snapshot_hit_count_for_db(&fx.db_path),
        hits + 1,
        "move + delete must hit incremental path"
    );
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        assert_all_views_parity(&fx.state, &db, &after_move_del, &[], "after move+delete");
    }
}

#[test]
fn incremental_project_mutations_rebuild_cleanly_and_match_fresh_build() {
    let _guard = lock_module_tests();
    let fx = setup_fixture("projects");
    let _ = read_cached(&fx.state);

    // 1. Rename P1 and update gitConfig + customAgents.
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        db.execute(
            "UPDATE projects SET name = 'Alpha Renamed', isPinned = 0, \
             gitConfigJson = '{\"confirmCommit\":true,\"primaryAction\":\"push\"}', \
             customAgentsJson = '[{\"agentId\":\"custom-claude-9\",\"name\":\"Claude Work\",\"icon\":\"claude\",\"command\":\"claude\"}]' \
             WHERE projectId = ?1",
            params![fx.p1],
        )
        .expect("update project");
        increment_presentation_revision(&db).expect("bump rev");
    }
    let snap1 = read_cached(&fx.state);
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        assert_all_views_parity(&fx.state, &db, &snap1, &[], "project rename+settings");
    }

    // 2. Add a new project P4.
    let p4_dir = fx._temp.path().join("delta");
    std::fs::create_dir_all(&p4_dir).expect("delta dir");
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        db.execute(
            "INSERT INTO projects (projectId, name, path, createdAt, updatedAt) \
             VALUES ('P4-added', 'Delta', ?1, '2026-12-28T06:00:00.000Z', '2026-12-28T06:00:00.000Z')",
            params![p4_dir.to_string_lossy().as_ref()],
        )
        .expect("insert P4");
        increment_presentation_revision(&db).expect("bump rev");
    }
    let snap2 = read_cached(&fx.state);
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        assert_all_views_parity(&fx.state, &db, &snap2, &[], "project added");
    }

    // 3. Park P2 to Recent Projects, then delete P3.
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        db.execute(
            "UPDATE projects SET isRecentProject = 1, recentClosedAt = '2026-12-28T07:00:00.000Z' \
             WHERE projectId = ?1",
            params![fx.p2],
        )
        .expect("park P2");
        db.execute("DELETE FROM projects WHERE projectId = ?1", params![fx.p3])
            .expect("delete P3");
        increment_presentation_revision(&db).expect("bump rev");
    }
    let snap3 = read_cached(&fx.state);
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        assert_all_views_parity(&fx.state, &db, &snap3, &[], "project park+delete");
    }
}

#[test]
fn incremental_auxiliary_tables_and_metadata_match_fresh_build() {
    let _guard = lock_module_tests();
    let fx = setup_fixture("aux");
    let _ = read_cached(&fx.state);

    // 1. notification_feed insert + delete (attention.notificationId)
    let hits = incremental_snapshot_hit_count_for_db(&fx.db_path);
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        db.execute(
            "INSERT INTO notification_feed (id, projectId, sessionId, kind, title, subtitle, body, attentionEventId, createdAt) \
             VALUES ('notif-1', ?1, ?2, 'finished', 'Done', '', 'Ready', ?3, '2026-12-28T01:00:00.000Z')",
            params![fx.p1, fx.s1, format!("attn-{}-1", fx.s1)],
        )
        .expect("insert notif");
    }
    let snap_notif = read_cached(&fx.state);
    assert_eq!(incremental_snapshot_hit_count_for_db(&fx.db_path), hits + 1);
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        assert_all_views_parity(&fx.state, &db, &snap_notif, &[], "notification_feed insert");
        db.execute("DELETE FROM notification_feed WHERE id = 'notif-1'", [])
            .expect("delete notif");
    }
    let snap_notif_del = read_cached(&fx.state);
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        assert_all_views_parity(
            &fx.state,
            &db,
            &snap_notif_del,
            &[],
            "notification_feed delete",
        );
    }

    // 2. delayed_sends insert + delete
    let hits = incremental_snapshot_hit_count_for_db(&fx.db_path);
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        db.execute(
            "INSERT INTO delayed_sends (projectId, sessionId, trigger, state, deadlineAt, createdAt, updatedAt) \
             VALUES (?1, ?2, 'timer', 'armed', '2099-01-01T00:00:00.000Z', \
             '2026-12-28T01:00:00.000Z', '2026-12-28T01:00:00.000Z')",
            params![fx.p1, fx.s2],
        )
        .expect("insert delayed send");
    }
    let snap_ds = read_cached(&fx.state);
    assert_eq!(incremental_snapshot_hit_count_for_db(&fx.db_path), hits + 1);
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        assert_all_views_parity(&fx.state, &db, &snap_ds, &[], "delayed_sends insert");
        db.execute("DELETE FROM delayed_sends", [])
            .expect("clear delayed sends");
    }
    let snap_ds_clear = read_cached(&fx.state);
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        assert_all_views_parity(&fx.state, &db, &snap_ds_clear, &[], "delayed_sends clear");
    }

    // 3. Coordinators + threads + work items + remote threads + closing main coordinator promotes backup!
    let s_c2 = format!("SC2-{}", fx.p1);
    let hits = incremental_snapshot_hit_count_for_db(&fx.db_path);
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        insert_session(
            &db,
            &fx.p1,
            &s_c2,
            "Second Coordinator",
            "running",
            &fx.p1_dir,
            json!({ "agentSessionId": format!("conv-{s_c2}") }),
            "2026-12-28T02:00:00.000Z",
        );
        db.execute(
            "INSERT INTO coordinators (projectId, sessionId, goal, instructions, memoryJson, createdAt, updatedAt) \
             VALUES (?1, ?2, 'Lead 1', '', '[]', '2026-12-28T01:00:00.000Z', '2026-12-28T01:00:00.000Z')",
            params![fx.p1, fx.s1],
        )
        .expect("insert coord 1");
        db.execute(
            "INSERT INTO coordinators (projectId, sessionId, goal, instructions, memoryJson, createdAt, updatedAt) \
             VALUES (?1, ?2, 'Lead 2', '', '[]', '2026-12-28T02:00:00.000Z', '2026-12-28T02:00:00.000Z')",
            params![fx.p1, s_c2],
        )
        .expect("insert coord 2");
        db.execute(
            "INSERT INTO coordinator_threads (projectId, sessionId, coordinatorProjectId, coordinatorSessionId, task, createdAt, updatedAt) \
             VALUES (?1, ?2, ?1, ?3, 'Work', '2026-12-28T02:00:00.000Z', '2026-12-28T02:00:00.000Z')",
            params![fx.p1, fx.s2, fx.s1],
        )
        .expect("insert thread");
        db.execute(
            "INSERT INTO coordinator_work_items (coordinatorProjectId, coordinatorSessionId, itemNumber, title, status, asksJson, createdAt, updatedAt) \
             VALUES (?1, ?2, 1, 'Item 1', 'in_progress', '[{\"tag\":\"Q1\",\"text\":\"Ok?\",\"askedAt\":\"2026-12-28T02:00:00.000Z\"}]', \
             '2026-12-28T02:00:00.000Z', '2026-12-28T02:00:00.000Z')",
            params![fx.p1, fx.s1],
        )
        .expect("insert work item");
        db.execute(
            "INSERT INTO coordinator_remote_threads (serverId, projectId, sessionId, coordinatorProjectId, coordinatorSessionId, task, title, lastState, createdAt, updatedAt) \
             VALUES ('S9r', 'Prem', 'Grem', ?1, ?2, 'Remote', 'Remote 1', 'working', '2026-12-28T02:00:00.000Z', '2026-12-28T02:00:00.000Z')",
            params![fx.p1, fx.s1],
        )
        .expect("insert remote thread");
    }
    let snap_coord = read_cached(&fx.state);
    assert_eq!(incremental_snapshot_hit_count_for_db(&fx.db_path), hits + 1);
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        assert_all_views_parity(&fx.state, &db, &snap_coord, &[], "coordinators added");
    }
    // Now close coordinator S1 -> S_C2 must automatically become isMainCoordinator in P1!
    let hits = incremental_snapshot_hit_count_for_db(&fx.db_path);
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        db.execute(
            "UPDATE sessions SET lifecycleState = 'stopped', \
             providerStateJson = '{\"lifecycleState\":\"missing\",\"provider\":\"zmx\"}' \
             WHERE projectId = ?1 AND sessionId = ?2",
            params![fx.p1, fx.s1],
        )
        .expect("close main coordinator");
        increment_presentation_revision(&db).expect("bump rev");
    }
    let snap_promoted = read_cached(&fx.state);
    assert_eq!(incremental_snapshot_hit_count_for_db(&fx.db_path), hits + 1);
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        assert_all_views_parity(
            &fx.state,
            &db,
            &snap_promoted,
            &[],
            "main coordinator successor promotion",
        );
    }

    // 4. lead_links + subworker_links
    let s_sub = format!("SUB-{}", fx.p2);
    let hits = incremental_snapshot_hit_count_for_db(&fx.db_path);
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        insert_session(
            &db,
            &fx.p2,
            &s_sub,
            "Subworker",
            "running",
            &fx.p2_dir,
            json!({ "agentSessionId": format!("conv-{s_sub}") }),
            "2026-12-28T03:00:00.000Z",
        );
        db.execute(
            "INSERT INTO lead_links (projectId, sessionId, leadProjectId, leadSessionId, createdAt, updatedAt) \
             VALUES (?1, ?2, ?3, ?4, '2026-12-28T03:00:00.000Z', '2026-12-28T03:00:00.000Z')",
            params![fx.p2, fx.s3, fx.p1, s_c2],
        )
        .expect("insert lead link");
        db.execute(
            "INSERT INTO subworker_links (serverId, projectId, sessionId, openerProjectId, openerSessionId, title, state, createdAt, updatedAt) \
             VALUES ('', ?1, ?2, ?1, ?3, 'Sub', 'working', '2026-12-28T03:00:00.000Z', '2026-12-28T03:00:00.000Z')",
            params![fx.p2, s_sub, fx.s3],
        )
        .expect("insert subworker link");
    }
    let snap_links = read_cached(&fx.state);
    assert_eq!(incremental_snapshot_hit_count_for_db(&fx.db_path), hits + 1);
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        assert_all_views_parity(&fx.state, &db, &snap_links, &[], "lead+subworker links");
    }

    // 5. chat sidecars: queued prompts, drafts, agent notes, stashed prompts (and clearing them)
    let hits = incremental_snapshot_hit_count_for_db(&fx.db_path);
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        db.execute(
            "INSERT INTO session_chat_queued_prompts (promptId, projectId, sessionId, position, text, state, createdAt, updatedAt) \
             VALUES ('qp-1', ?1, ?2, 1, 'Do work', 'queued', '2026-12-28T03:00:00.000Z', '2026-12-28T03:00:00.000Z')",
            params![fx.p1, s_c2],
        )
        .expect("insert queued prompt");
        db.execute(
            "INSERT INTO session_chat_drafts (projectId, sessionId, content, originClientId, updatedAt) \
             VALUES (?1, ?2, 'Hello draft', 'c1', '2026-12-28T03:00:00.000Z')",
            params![fx.p1, s_c2],
        )
        .expect("insert draft");
        db.execute(
            "INSERT INTO session_agent_notes (agentSessionId, note, projectId, sessionId, createdAt, updatedAt) \
             VALUES (?1, 'Important note', ?2, ?3, '2026-12-28T03:00:00.000Z', '2026-12-28T03:00:00.000Z')",
            params![format!("conv-{s_c2}"), fx.p1, s_c2],
        )
        .expect("insert agent note");
        db.execute(
            "INSERT INTO stashed_prompts (promptId, content, projectId, sessionId, agentSessionId, createdAt, updatedAt) \
             VALUES ('sp-1', 'Saved prompt', ?1, ?2, ?3, '2026-12-28T03:00:00.000Z', '2026-12-28T03:00:00.000Z')",
            params![fx.p1, s_c2, format!("conv-{s_c2}")],
        )
        .expect("insert stashed prompt");
    }
    let snap_sidecars = read_cached(&fx.state);
    assert_eq!(incremental_snapshot_hit_count_for_db(&fx.db_path), hits + 1);
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        assert_all_views_parity(&fx.state, &db, &snap_sidecars, &[], "chat sidecars insert");
        db.execute("DELETE FROM session_chat_queued_prompts", [])
            .expect("del qp");
        db.execute("DELETE FROM session_chat_drafts", [])
            .expect("del drafts");
        db.execute("DELETE FROM session_agent_notes", [])
            .expect("del notes");
        db.execute("DELETE FROM stashed_prompts", [])
            .expect("del stashed");
    }
    let snap_sidecars_clear = read_cached(&fx.state);
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        assert_all_views_parity(
            &fx.state,
            &db,
            &snap_sidecars_clear,
            &[],
            "chat sidecars clear",
        );
    }

    // 6. Top-level metadata docs (`closeAfterDone`, `workspaceGroups`, `customSessionTags`)
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        db.execute(
            "INSERT INTO metadata (key, value, updatedAt) VALUES ('closeAfterDone', ?1, '2026-12-28T04:00:00.000Z') \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![json!([{ "projectId": fx.p1, "sessionId": fx.s2 }]).to_string()],
        )
        .expect("arm closeAfterDone");
        db.execute(
            "INSERT INTO metadata (key, value, updatedAt) VALUES ('customSessionTags', ?1, '2026-12-28T04:00:00.000Z') \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![json!([{"id": "custom-1", "name": "Urgent", "icon": "flame", "color": "#ef4444"}]).to_string()],
        )
        .expect("write customSessionTags");
    }
    let snap_meta = read_cached(&fx.state);
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        assert_all_views_parity(&fx.state, &db, &snap_meta, &[], "metadata docs update");
    }
}

#[test]
fn incremental_in_memory_overlays_and_caches_match_fresh_build() {
    let _guard = lock_module_tests();
    let fx = setup_fixture("overlays");
    let mut icon_guard = ProjectIconGuard { paths: Vec::new() };
    let mut git_guard = SessionGitStatusGuard { cwds: Vec::new() };
    let mut secret_guard = SecretGuard { ids: Vec::new() };
    let mut stuck_guard = StuckGuard { keys: Vec::new() };
    let _cad_guard = CloseAfterDoneGuard {
        key: (fx.p1.clone(), fx.s2.clone()),
    };

    // Arm closeAfterDone in DB first so deadline overlay applies cleanly.
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        db.execute(
            "INSERT INTO metadata (key, value, updatedAt) VALUES ('closeAfterDone', ?1, '2026-12-28T04:00:00.000Z') \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![json!([{ "projectId": fx.p1, "sessionId": fx.s2 }]).to_string()],
        )
        .expect("arm closeAfterDone");
    }
    let _ = read_cached(&fx.state);

    // 1. Project icon cache mutation
    icon_guard.paths.push(fx.p1_dir.clone());
    set_cached_project_icon_for_test(
        &fx.p1_dir,
        Some(ProjectIcon {
            data_url: "data:image/png;base64,iVBORw0KGgo=".to_string(),
            content_hash: 202,
            source_relative_path: "favicon.png".to_string(),
        }),
    );
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        let snap = read_cached(&fx.state);
        assert_all_views_parity(&fx.state, &db, &snap, &[], "project_icon cache update");
    }

    // 2. Session git status cache mutation
    git_guard.cwds.push(fx.p1_dir.clone());
    set_cached_session_git_status_for_test(
        &fx.p1_dir,
        Some(SessionGitStatus {
            branch: Some("feat/w136".to_string()),
            additions: 42,
            deletions: 7,
            pull_request: Some(SessionPullRequest {
                number: 999,
                state: PullRequestState::Open,
                url: Some("https://github.com/example/repo/pull/999".to_string()),
            }),
            updated_at: "2026-12-28T05:00:00.000Z".to_string(),
        }),
    );
    {
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        let snap = read_cached(&fx.state);
        assert_all_views_parity(&fx.state, &db, &snap, &[], "session_git_status update");
    }

    // 3. Pending secret request + stuck + closeAfterDone countdown overlays
    let created = crate::secret_requests::create(NewSecretRequest {
        project_id: fx.p1.clone(),
        session_id: fx.s1.clone(),
        forwarded_to: None,
        label: "API Key".to_string(),
        reason: "Parity test".to_string(),
        placeholder: None,
        accepts_reference: false,
        timeout: std::time::Duration::from_secs(60),
        ask_again: true,
    })
    .expect("create secret request");
    secret_guard.ids.push(created.id.clone());
    stuck_guard.keys.push((fx.p1.clone(), fx.s2.clone()));
    crate::coordinators::set_session_quiet_for_test(
        crate::coordinators::QuietOwner::Sessions,
        (fx.p1.clone(), fx.s2.clone()),
        Some(crate::coordinators::SessionQuiet {
            last_output_at: Some(1_700_000_000_000),
            quiet_since: 1_700_000_000_000,
            stalled: true,
            stuck: true,
        }),
    );
    let _ = crate::close_after_done::step(&(fx.p1.clone(), fx.s2.clone()), true, 1_700_000_000_000);
    {
        let snap = read_cached(&fx.state);
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        assert_all_views_parity(&fx.state, &db, &snap, &[], "secret+stuck+cad overlays");
    }

    // Answer secret & clear stuck -> verify fields vanish cleanly.
    crate::secret_requests::answer(
        &fx.state.paths,
        &fx.p1,
        &fx.s1,
        &created.id,
        SecretAnswer::Decline,
    )
    .expect("decline secret request");
    crate::coordinators::set_session_quiet_for_test(
        crate::coordinators::QuietOwner::Sessions,
        (fx.p1.clone(), fx.s2.clone()),
        None,
    );
    {
        let snap = read_cached(&fx.state);
        let db = open_gxserver_database(&fx.state.paths).expect("open db");
        assert_all_views_parity(&fx.state, &db, &snap, &[], "overlays cleared");
    }
}

#[test]
fn incremental_external_unpooled_db_write_reanchors_immediately() {
    let _guard = lock_module_tests();
    let fx = setup_fixture("external");
    let first = read_cached(&fx.state);
    assert_eq!(
        first.snapshot(false)["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["sessionId"] == json!(fx.s1))
            .unwrap()["title"],
        json!("Alpha One")
    );

    // Mutate state.db via a raw unpooled Connection (simulating an external process bypassing
    // pooled SQLite update_hook) WITHOUT bumping presentationRevision.
    {
        let external = Connection::open(&fx.state.paths.state_db_file).expect("open external db");
        external
            .execute(
                "UPDATE sessions SET title = 'External Unpooled Title' WHERE projectId = ?1 AND sessionId = ?2",
                params![fx.p1, fx.s1],
            )
            .expect("external update");
    }

    let second = read_cached(&fx.state);
    assert_eq!(
        second.snapshot(false)["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["sessionId"] == json!(fx.s1))
            .unwrap()["title"],
        json!("External Unpooled Title"),
        "external unpooled write must invalidate both exact cache and incremental base"
    );
    let db = open_gxserver_database(&fx.state.paths).expect("open db");
    assert_all_views_parity(
        &fx.state,
        &db,
        &second,
        &[],
        "after external unpooled write",
    );
}

#[test]
fn incremental_concurrent_rapid_burst_preserves_consistency_and_parity() {
    let _guard = lock_module_tests();
    let fx = setup_fixture("burst");
    let _ = read_cached(&fx.state);

    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut writers = Vec::new();
    for worker in 0..4usize {
        let state = Arc::clone(&fx.state);
        let (pid, sid) = match worker % 3 {
            0 => (fx.p1.clone(), fx.s1.clone()),
            1 => (fx.p1.clone(), fx.s2.clone()),
            _ => (fx.p2.clone(), fx.s3.clone()),
        };
        writers.push(std::thread::spawn(move || {
            for iter in 0..25usize {
                let db = open_gxserver_database(&state.paths).expect("open db");
                db.execute(
                    "UPDATE sessions SET title = ?1, isPinned = ?2, updatedAt = ?3, lastActiveAt = ?3 \
                     WHERE projectId = ?4 AND sessionId = ?5",
                    params![
                        format!("Burst w{worker}-i{iter}"),
                        (iter % 2) as i64,
                        format!("2026-12-28T09:{:02}:{:02}.000Z", worker, iter),
                        pid,
                        sid,
                    ],
                )
                .expect("burst update");
                let _ = increment_presentation_revision(&db);
            }
        }));
    }

    let mut readers = Vec::new();
    for _ in 0..2 {
        let state = Arc::clone(&fx.state);
        let done = Arc::clone(&done);
        readers.push(std::thread::spawn(move || {
            let mut count = 0usize;
            while !done.load(std::sync::atomic::Ordering::Acquire) || count < 10 {
                let cached = read_cached(&state);
                let view = cached
                    .http_view(false, IconViewMode::Inline)
                    .expect("parts view");
                let text = serde_json::to_string(&view).expect("serialize http view");
                let parsed: Value = serde_json::from_str(&text).expect("valid json");
                assert!(parsed["projects"].is_array());
                assert!(parsed["sessions"].is_array());
                let ws = cached.ws_event(&state.metadata.server_id, None, true);
                let ws_parsed: Value =
                    serde_json::from_str(ws.text().trim_end()).expect("valid ws json");
                assert_eq!(ws_parsed["type"], json!("presentationSnapshot"));
                count += 1;
            }
        }));
    }

    for handle in writers {
        handle.join().expect("writer join");
    }
    done.store(true, std::sync::atomic::Ordering::Release);
    for handle in readers {
        handle.join().expect("reader join");
    }

    // At quiescent end, cached/incremental snapshot must match fresh build_snapshot 100%.
    let final_snap = read_cached(&fx.state);
    let db = open_gxserver_database(&fx.state.paths).expect("open db");
    assert_all_views_parity(&fx.state, &db, &final_snap, &[], "post-burst quiescent");
}
