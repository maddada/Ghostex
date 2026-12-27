use std::sync::Mutex;
use std::time::Duration;

use super::*;
use crate::autopilot::{AutopilotConfig, Scope, Tier};
use crate::paths::{get_gxserver_paths, GxserverPaths};
use crate::presentation::{
    get_cached_presentation_snapshot, is_presentation_snapshot_table, presentation_db_write_track,
    presentation_snapshot_cache_key, snapshot_cache_fifo_evictions, DbFileStamp,
    PresentationSnapshotOverlays,
};
use crate::secret_requests::{ForwardedSecretTarget, NewSecretRequest, SecretAnswer};
use crate::storage::open_gxserver_database;
use rusqlite::{params, Connection, TransactionBehavior};
use serde_json::{json, Value};

/// Serializes tests in this module so our own overlay mutations and 4-entry snapshot cache
/// lookups never race with sibling tests in this file.
static TEST_LOCK: Mutex<()> = Mutex::new(());

fn lock_module_tests() -> std::sync::MutexGuard<'static, ()> {
    TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

struct RemoteBackgroundGuard {
    key: (String, String, String),
}

impl Drop for RemoteBackgroundGuard {
    fn drop(&mut self) {
        let _ = crate::coordinators::note_remote_thread_background(&self.key, false);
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

struct SecretRequestGuard {
    ids: Vec<String>,
}

impl SecretRequestGuard {
    fn new() -> Self {
        Self { ids: Vec::new() }
    }

    fn track(&mut self, id: String) {
        self.ids.push(id);
    }
}

impl Drop for SecretRequestGuard {
    fn drop(&mut self) {
        for id in &self.ids {
            let _ = crate::secret_requests::cancel(id);
        }
    }
}

struct AutopilotGuard {
    paths: GxserverPaths,
    previous: AutopilotConfig,
    session: (String, String),
}

impl Drop for AutopilotGuard {
    fn drop(&mut self) {
        let previous = self.previous.clone();
        let _ = crate::autopilot::update_config(&self.paths, |cfg| *cfg = previous);
        crate::autopilot::clear_left_for_user(&self.session.0, &self.session.1);
        crate::autopilot::clear_user_interrupt_for_tests(&self.session.0, &self.session.1);
        crate::coordinators::set_session_quiet_for_test(
            crate::coordinators::QuietOwner::Sessions,
            self.session.clone(),
            None,
        );
    }
}

fn setup_snapshot_fixture(tag: &str) -> (tempfile::TempDir, Arc<AppState>, String, String, String) {
    let temp = tempfile::tempdir().expect("tempdir");
    let project_dir = temp.path().join("workspace");
    std::fs::create_dir_all(&project_dir).expect("project dir");
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let state = test_app_state(paths);
    let pid = format!("P-{tag}");
    let g1 = format!("G1-{tag}");
    let g2 = format!("G2-{tag}");
    let conv_g1 = format!("conv-{g1}");
    {
        let db = open_gxserver_database(&state.paths).expect("open db");
        db.execute(
            "INSERT INTO projects (projectId, name, path, createdAt, updatedAt) \
             VALUES (?1, 'Alpha', ?2, '2026-12-27T00:00:00.000Z', '2026-12-27T00:00:00.000Z')",
            params![pid, project_dir.to_string_lossy().as_ref()],
        )
        .expect("insert project");
        db.execute(
            "INSERT INTO sessions (projectId, sessionId, kind, title, lifecycleState, \
             providerStateJson, zmxName, cwd, agentId, launchSettingsJson, runtimeSettingsJson, \
             createdAt, updatedAt, lastActiveAt) \
             VALUES (?1, ?2, 'agent', 'Primary', 'running', \
             '{\"lifecycleState\":\"exists\",\"provider\":\"zmx\"}', ?3, ?4, 'claude', \
             '{}', ?5, '2026-12-27T00:00:00.000Z', '2026-12-27T00:00:00.000Z', \
             '2026-12-27T00:00:00.000Z')",
            params![
                pid,
                g1,
                format!("S7k-{pid}-{g1}"),
                project_dir.to_string_lossy().as_ref(),
                json!({
                    "agentSessionId": conv_g1,
                    "agentActivity": {
                        "activity": "attention",
                        "attentionSource": "turnComplete",
                        "attentionEventId": format!("attn-{g1}-1"),
                        "lastChangedAt": "2026-12-27T00:00:00.000Z",
                    },
                })
                .to_string(),
            ],
        )
        .expect("insert session G1");
        db.execute(
            "INSERT INTO sessions (projectId, sessionId, kind, title, lifecycleState, \
             providerStateJson, zmxName, cwd, agentId, launchSettingsJson, runtimeSettingsJson, \
             createdAt, updatedAt, lastActiveAt) \
             VALUES (?1, ?2, 'agent', 'Helper', 'running', \
             '{\"lifecycleState\":\"exists\",\"provider\":\"zmx\"}', ?3, ?4, 'claude', \
             '{}', '{}', '2026-12-27T00:00:01.000Z', '2026-12-27T00:00:01.000Z', \
             '2026-12-27T00:00:01.000Z')",
            params![
                pid,
                g2,
                format!("S7k-{pid}-{g2}"),
                project_dir.to_string_lossy().as_ref(),
            ],
        )
        .expect("insert session G2");
    }
    (temp, state, pid, g1, g2)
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

fn find_session<'a>(snapshot: &'a Value, session_id: &str) -> &'a Value {
    snapshot["sessions"]
        .as_array()
        .expect("sessions array")
        .iter()
        .find(|session| session["sessionId"].as_str() == Some(session_id))
        .unwrap_or_else(|| panic!("session {session_id} missing from snapshot"))
}

fn current_cache_key(state: &AppState) -> (crate::presentation::PresentationSnapshotCacheKey, u64) {
    let db = open_gxserver_database(&state.paths).expect("open db");
    let auto_settle_after_days =
        crate::session_lifecycle::read_sweep_auto_settle_after_days(&state.paths);
    let sidebar_v2_selected = crate::session_lifecycle::read_sidebar_v2_selected(&state.paths);
    let sidebar_spaces_enabled = crate::sidebar_spaces::read_sidebar_spaces_enabled(&state.paths);
    let changes = state.event_hub.presentation_change_count();
    let rev = crate::presentation::read_presentation_revision(&db).expect("rev");
    let (key, any_gen) = presentation_snapshot_cache_key(
        &db,
        &state.metadata.server_id,
        rev,
        auto_settle_after_days,
        sidebar_v2_selected,
        sidebar_spaces_enabled,
        changes,
    );
    (key.expect("cache key"), any_gen)
}

#[test]
fn unrelated_wal_writes_do_not_invalidate_presentation_snapshot_cache() {
    let _module_guard = lock_module_tests();
    let (_temp, state, pid, g1, g2) = setup_snapshot_fixture("unrelated");
    let db_path = {
        let db = open_gxserver_database(&state.paths).expect("open db");
        db.path().expect("db path").to_string()
    };
    let track = presentation_db_write_track(&db_path);

    // Part 1 (unconditional, per-DB): writing to all 9 non-presentation tables + WAL checkpoint +
    // non-presentation hub broadcasts mutates DbFileStamp and advances any_pooled_write_gen, while
    // never touching presentation_db_write_gen or presentation_active_writers.
    {
        let (key_before, any_before) = current_cache_key(&state);
        let stamp_before = DbFileStamp::read(&db_path);
        let changes_before = state.event_hub.presentation_change_count();
        {
            let db = open_gxserver_database(&state.paths).expect("open db");
            let tx = rusqlite::Transaction::new_unchecked(&db, TransactionBehavior::Immediate)
                .expect("begin tx");
            let nonce = any_before;
            tx.execute(
                "INSERT INTO session_chat_resources \
                 (projectId, sessionId, entriesJson, pagesJson, entryCount, updatedAt) \
                 VALUES (?1, ?2, '[]', '[]', ?3, '2026-12-27T00:01:00.000Z') \
                 ON CONFLICT(projectId, sessionId) DO UPDATE SET entryCount = excluded.entryCount",
                params![pid, g1, nonce as i64],
            )
            .expect("write session_chat_resources");
            tx.execute(
                "INSERT INTO chat_message_numbers \
                 (projectId, sessionId, number, messageId, sentAt, textHash, quote, lineCount, charCount, createdAt) \
                 VALUES (?1, ?2, ?3, ?4, 1000, 'abc', 'hi', 1, 2, '2026-12-27T00:01:00.000Z')",
                params![pid, g1, nonce as i64, format!("msg-{nonce}")],
            )
            .expect("write chat_message_numbers");
            tx.execute(
                "INSERT INTO agent_message_deliveries \
                 (senderProjectId, senderSessionId, sendRequestId, projectId, sessionId, needles, sentAtMs, state, updatedAtMs) \
                 VALUES (?1, ?2, ?3, ?1, ?4, '[]', 1000, 'delivered', 1001)",
                params![pid, g1, format!("req-deliv-{nonce}"), g2],
            )
            .expect("write agent_message_deliveries");
            tx.execute(
                "INSERT INTO session_chat_send_requests \
                 (projectId, sessionId, sendRequestId, endpoint, state, needles, createdAtMs, updatedAtMs) \
                 VALUES (?1, ?2, ?3, 'sendSessionChatMessage', 'sent', '[]', 1000, 1001)",
                params![pid, g1, format!("req-send-{nonce}")],
            )
            .expect("write session_chat_send_requests");
            tx.execute(
                "INSERT INTO session_handovers \
                 (handoverId, fromProjectId, fromSessionId, toProjectId, toSessionId, fromAgent, toAgent, mode, createdAt) \
                 VALUES (?1, ?2, ?3, ?2, ?4, 'claude', 'claude', 'new_session', '2026-12-27T00:01:00.000Z')",
                params![format!("ho-{nonce}"), pid, g1, g2],
            )
            .expect("write session_handovers");
            tx.execute(
                "INSERT INTO app_user_data (itemKind, itemId, content, title, createdAt, updatedAt) \
                 VALUES ('pinnedPrompt', ?1, 'hello', 't', '2026-12-27T00:01:00.000Z', '2026-12-27T00:01:00.000Z')",
                [format!("pp-{nonce}")],
            )
            .expect("write app_user_data");
            tx.execute(
                "INSERT INTO automations (automationId, projectId, agentId, name, prompt, enabled, scheduleJson, executionModeJson, createdAt, updatedAt) \
                 VALUES (?1, ?2, 'claude', 'Check', 'run', 0, '{}', '{}', '2026-12-27T00:01:00.000Z', '2026-12-27T00:01:00.000Z')",
                params![format!("auto-{nonce}"), pid],
            )
            .expect("write automations");
            tx.execute(
                "INSERT INTO automation_runs (runId, automationId, projectId, status, createdAt, updatedAt) \
                 VALUES (?1, ?2, ?3, 'no_findings', '2026-12-27T00:01:00.000Z', '2026-12-27T00:01:00.000Z')",
                params![format!("run-{nonce}"), format!("auto-{nonce}"), pid],
            )
            .expect("write automation_runs");
            tx.execute(
                "INSERT INTO work_ticket_titles (workspaceId, sourceId, ticketId, title, updatedAt) \
                 VALUES ('personal', 'github', ?1, 'Speed', '2026-12-27T00:01:00.000Z')",
                [format!("T-{nonce}")],
            )
            .expect("write work_ticket_titles");
            tx.commit().expect("commit unrelated writes");
            db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
                .expect("wal checkpoint");
        }
        state
            .event_hub
            .broadcast(json!({ "type": "sessionChatDelta", "sessionId": g1 }));
        state
            .event_hub
            .broadcast(json!({ "type": "agentModelCatalogChanged" }));

        let stamp_after = DbFileStamp::read(&db_path);
        assert_ne!(
            stamp_before, stamp_after,
            "unrelated WAL writes + checkpoint must mutate DbFileStamp (would have missed before)"
        );
        assert!(
            track.any_pooled_write_gen() > any_before,
            "pooled unrelated writes must advance any_pooled_write_gen"
        );
        assert_eq!(
            track.active_writers(),
            0,
            "unrelated writes must never mark presentation_active_writers"
        );
        assert_eq!(
            state.event_hub.presentation_change_count(),
            changes_before,
            "non-presentation hub broadcasts must not bump presentation_change_count"
        );
        let (key_after, _) = current_cache_key(&state);
        assert_eq!(
            key_before.presentation_db_write_gen(),
            key_after.presentation_db_write_gen(),
            "unrelated WAL writes must not bump presentation_db_write_gen"
        );
    }

    // Part 2: prove end-to-end `read_cached_full_presentation_snapshot_in_sequence` hits the exact
    // cached `Arc<Value>` across unrelated WAL writes + checkpoint. Guard the entire `[before ..
    // after]` window against BOTH concurrent process-global overlay bumps AND FIFO eviction from
    // the 4-slot process-global `snapshot_cache` by unrelated parallel tests in `cargo test`.
    let mut verified = false;
    for attempt in 0..20u64 {
        let overlays_start = PresentationSnapshotOverlays::read();
        let evictions_start = snapshot_cache_fifo_evictions();
        let before = read_cached(&state);
        let (key_before, any_before) = current_cache_key(&state);
        let stamp_before = DbFileStamp::read(&db_path);

        {
            let db = open_gxserver_database(&state.paths).expect("open db");
            db.execute(
                "INSERT INTO session_handovers \
                 (handoverId, fromProjectId, fromSessionId, toProjectId, toSessionId, fromAgent, toAgent, mode, createdAt) \
                 VALUES (?1, ?2, ?3, ?2, ?4, 'claude', 'claude', 'new_session', '2026-12-27T00:02:00.000Z')",
                params![format!("ho-hit-{attempt}-{any_before}"), pid, g1, g2],
            )
            .expect("write session_handovers");
            db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
                .expect("wal checkpoint");
        }
        state
            .event_hub
            .broadcast(json!({ "type": "sessionChatDelta", "sessionId": g1 }));

        let stamp_after = DbFileStamp::read(&db_path);
        assert_ne!(stamp_before, stamp_after);
        let (key_after, any_after) = current_cache_key(&state);
        assert!(any_after > any_before);
        assert_eq!(
            key_before.presentation_db_write_gen(),
            key_after.presentation_db_write_gen()
        );

        let after = read_cached(&state);
        let overlays_end = PresentationSnapshotOverlays::read();
        let evictions_end = snapshot_cache_fifo_evictions();
        if overlays_start != overlays_end || evictions_start != evictions_end {
            continue;
        }
        assert_eq!(key_before, key_after);
        assert!(
            Arc::ptr_eq(&before.snapshot(false), &after.snapshot(false)),
            "read_cached_full_presentation_snapshot_in_sequence must hit cache across unrelated WAL writes"
        );
        verified = true;
        break;
    }
    assert!(
        verified,
        "failed to observe an interference-free cache-hit window across retries"
    );

    // Sanity check table classification directly.
    for unrelated in [
        "session_chat_resources",
        "chat_message_numbers",
        "agent_message_deliveries",
        "session_chat_send_requests",
        "session_handovers",
        "app_user_data",
        "automations",
        "automation_runs",
        "work_ticket_titles",
    ] {
        assert!(!is_presentation_snapshot_table(unrelated), "{unrelated}");
    }
}

#[test]
fn non_broadcasting_relevant_db_writes_invalidate_presentation_snapshot_immediately() {
    let _module_guard = lock_module_tests();
    let (_temp, state, pid, g1, g2) = setup_snapshot_fixture("relevant");
    let g3 = "G3-relevant".to_string();
    let g4 = "G4-relevant".to_string();
    let g5 = "G5-relevant".to_string();
    let conv_g1 = format!("conv-{g1}");
    let attn_g1 = format!("attn-{g1}-1");

    let initial = read_cached(&state);
    assert!(find_session(&initial.snapshot(false), &g1)
        .get("queuedPromptCount")
        .is_none());

    // 1. Queued prompt (`session_chat_queued_prompts`)
    {
        let db = open_gxserver_database(&state.paths).expect("open db");
        db.execute(
            "INSERT INTO session_chat_queued_prompts \
             (promptId, projectId, sessionId, position, text, state, createdAt, updatedAt) \
             VALUES ('qp-1', ?1, ?2, 1, 'next step', 'queued', '2026-12-27T00:01:00.000Z', '2026-12-27T00:01:00.000Z')",
            params![pid, g1],
        )
        .expect("insert queued prompt");
    }
    let after_queue = read_cached(&state);
    assert!(!Arc::ptr_eq(
        &initial.snapshot(false),
        &after_queue.snapshot(false)
    ));
    assert_eq!(
        find_session(&after_queue.snapshot(false), &g1)["queuedPromptCount"],
        json!(1)
    );

    // 2. Composer draft (`session_chat_drafts`)
    {
        let db = open_gxserver_database(&state.paths).expect("open db");
        db.execute(
            "INSERT INTO session_chat_drafts (projectId, sessionId, content, originClientId, updatedAt) \
             VALUES (?1, ?2, 'unsent text', 'c1', '2026-12-27T00:01:00.000Z')",
            params![pid, g1],
        )
        .expect("insert draft");
    }
    let after_draft = read_cached(&state);
    assert_eq!(
        find_session(&after_draft.snapshot(false), &g1)["hasComposerDraft"],
        json!(true)
    );

    // 3. Stashed prompt (`stashed_prompts`)
    {
        let db = open_gxserver_database(&state.paths).expect("open db");
        db.execute(
            "INSERT INTO stashed_prompts (promptId, content, projectId, sessionId, agentSessionId, createdAt, updatedAt) \
             VALUES ('sp-1', 'keep this', ?1, ?2, ?3, '2026-12-27T00:01:00.000Z', '2026-12-27T00:01:00.000Z')",
            params![pid, g1, conv_g1],
        )
        .expect("insert stashed prompt");
    }
    let after_stash = read_cached(&state);
    assert_eq!(
        find_session(&after_stash.snapshot(false), &g1)["stashedPromptCount"],
        json!(1)
    );

    // 4. Session agent note (`session_agent_notes`)
    {
        let db = open_gxserver_database(&state.paths).expect("open db");
        db.execute(
            "INSERT INTO session_agent_notes (agentSessionId, note, projectId, sessionId, createdAt, updatedAt) \
             VALUES (?1, 'important note', ?2, ?3, '2026-12-27T00:01:00.000Z', '2026-12-27T00:01:00.000Z')",
            params![conv_g1, pid, g1],
        )
        .expect("insert agent note");
    }
    let after_note = read_cached(&state);
    assert_eq!(
        find_session(&after_note.snapshot(false), &g1)["sessionNote"],
        json!("important note")
    );

    // 5. Notification feed (`notification_feed`) — even when `notificationFeedChanged` (which is
    // excluded from `presentation_changes`) is broadcast, `attention.notificationId` updates!
    {
        let db = open_gxserver_database(&state.paths).expect("open db");
        db.execute(
            "INSERT INTO notification_feed \
             (id, projectId, sessionId, kind, title, subtitle, body, attentionEventId, createdAt) \
             VALUES ('notif-1', ?1, ?2, 'finished', 'Done', '', '', ?3, '2026-12-27T00:01:00.000Z')",
            params![pid, g1, attn_g1],
        )
        .expect("insert notification_feed");
    }
    state
        .event_hub
        .broadcast(json!({ "type": "notificationFeedChanged" }));
    let after_notif = read_cached(&state);
    assert_eq!(
        find_session(&after_notif.snapshot(false), &g1)["attention"]["notificationId"],
        json!("notif-1")
    );

    // 6. Delayed send (`delayed_sends`)
    {
        let db = open_gxserver_database(&state.paths).expect("open db");
        db.execute(
            "INSERT INTO delayed_sends \
             (projectId, sessionId, trigger, state, createdAt, updatedAt) \
             VALUES (?1, ?2, 'agentStops', 'armed', '2026-12-27T00:01:00.000Z', '2026-12-27T00:01:00.000Z')",
            params![pid, g1],
        )
        .expect("insert delayed_sends");
    }
    let after_delayed = read_cached(&state);
    assert_eq!(
        find_session(&after_delayed.snapshot(false), &g1)["sendWhenAgentStopsActive"],
        json!(true)
    );

    // 7. Coordinators, coordinator_threads, coordinator_work_items, coordinator_remote_threads,
    // and in-memory remote_background overlay (RAII cleanup guard)!
    {
        let db = open_gxserver_database(&state.paths).expect("open db");
        db.execute(
            "INSERT INTO coordinators (projectId, sessionId, goal, instructions, memoryJson, createdAt, updatedAt) \
             VALUES (?1, ?2, 'Ship fast', '', '[]', '2026-12-27T00:01:00.000Z', '2026-12-27T00:01:00.000Z')",
            params![pid, g1],
        )
        .expect("insert coordinator");
    }
    let after_coord = read_cached(&state);
    assert_eq!(
        find_session(&after_coord.snapshot(false), &g1)["coordinatorRole"],
        json!("coordinator")
    );
    {
        let db = open_gxserver_database(&state.paths).expect("open db");
        db.execute(
            "INSERT INTO coordinator_threads \
             (projectId, sessionId, coordinatorProjectId, coordinatorSessionId, task, createdAt, updatedAt) \
             VALUES (?1, ?2, ?1, ?3, 'subtask', '2026-12-27T00:01:00.000Z', '2026-12-27T00:01:00.000Z')",
            params![pid, g2, g1],
        )
        .expect("insert coordinator_thread");
    }
    let after_thread = read_cached(&state);
    assert_eq!(
        find_session(&after_thread.snapshot(false), &g2)["coordinatorSessionId"],
        json!(g1)
    );
    {
        let db = open_gxserver_database(&state.paths).expect("open db");
        let item = crate::coordinators::WorkItem {
            number: 1,
            title: "Ship".into(),
            asks: vec![crate::coordinators::WorkAsk {
                tag: "Q1".into(),
                text: "Confirm?".into(),
                asked_at: "2026-12-27T00:01:00.000Z".into(),
                ..crate::coordinators::WorkAsk::default()
            }],
            ..crate::coordinators::WorkItem::default()
        };
        crate::coordinators::write_work_item(&db, &(pid.clone(), g1.clone()), &item)
            .expect("write work item");
    }
    let after_work_item = read_cached(&state);
    assert_eq!(
        find_session(&after_work_item.snapshot(false), &g1)["pendingQuestionCount"],
        json!(1)
    );
    {
        let remote_guard = RemoteBackgroundGuard {
            key: (
                "S9r-psc-rel".to_string(),
                "P9-psc-rel".to_string(),
                "G9-psc-rel".to_string(),
            ),
        };
        {
            let db = open_gxserver_database(&state.paths).expect("open db");
            db.execute(
                "INSERT INTO coordinator_remote_threads \
                 (serverId, projectId, sessionId, coordinatorProjectId, coordinatorSessionId, task, title, lastState, createdAt, updatedAt) \
                 VALUES (?1, ?2, ?3, ?4, ?5, 'remote task', 'Remote', 'working', '2026-12-27T00:01:00.000Z', '2026-12-27T00:01:00.000Z')",
                params![remote_guard.key.0, remote_guard.key.1, remote_guard.key.2, pid, g1],
            )
            .expect("insert remote thread");
        }
        let after_remote = read_cached(&state);
        assert_eq!(
            find_session(&after_remote.snapshot(false), &g1)["coordinatorRemoteThreads"][0]
                ["sessionId"],
            json!(remote_guard.key.2)
        );
        assert!(
            find_session(&after_remote.snapshot(false), &g1)["coordinatorRemoteThreads"][0]
                .get("backgroundWork")
                .is_none()
        );
        assert!(crate::coordinators::note_remote_thread_background(
            &remote_guard.key,
            true
        ));
        let after_remote_bg = read_cached(&state);
        assert_eq!(
            find_session(&after_remote_bg.snapshot(false), &g1)["coordinatorRemoteThreads"][0]
                ["backgroundWork"],
            json!(true)
        );
    }

    // 8. Fork families (`sessions` write without broadcasting)
    {
        let db = open_gxserver_database(&state.paths).expect("open db");
        db.execute(
            "INSERT INTO sessions (projectId, sessionId, kind, title, lifecycleState, \
             providerStateJson, zmxName, cwd, agentId, launchSettingsJson, runtimeSettingsJson, \
             restoredFromSessionId, createdAt, updatedAt, lastActiveAt) \
             VALUES (?1, ?2, 'agent', 'Fork Child', 'running', \
             '{\"lifecycleState\":\"exists\",\"provider\":\"zmx\"}', ?3, '/tmp', 'claude', \
             '{}', ?4, ?5, \
             '2026-12-27T00:02:00.000Z', '2026-12-27T00:02:00.000Z', '2026-12-27T00:02:00.000Z')",
            params![
                pid,
                g3,
                format!("S7k-{pid}-{g3}"),
                json!({ "forkedFromSessionId": g1 }).to_string(),
                g1,
            ],
        )
        .expect("insert forked session G3");
    }
    let after_fork = read_cached(&state);
    assert_eq!(
        find_session(&after_fork.snapshot(false), &g3)["forkedFromSessionId"],
        json!(g1)
    );
    assert_eq!(
        find_session(&after_fork.snapshot(false), &g1)["forkBranchCount"],
        json!(2)
    );

    // 9. Lead links (`lead_links`) and Subworker links (`subworker_links`)
    {
        let db = open_gxserver_database(&state.paths).expect("open db");
        db.execute(
            "INSERT INTO sessions (projectId, sessionId, kind, title, lifecycleState, \
             providerStateJson, zmxName, cwd, agentId, launchSettingsJson, runtimeSettingsJson, \
             createdAt, updatedAt, lastActiveAt) \
             VALUES (?1, ?2, 'agent', 'Sub', 'running', \
             '{\"lifecycleState\":\"exists\",\"provider\":\"zmx\"}', ?3, '/tmp', 'claude', \
             '{}', '{}', '2026-12-27T00:03:00.000Z', '2026-12-27T00:03:00.000Z', '2026-12-27T00:03:00.000Z')",
            params![pid, g4, format!("S7k-{pid}-{g4}")],
        )
        .expect("insert G4");
        db.execute(
            "INSERT INTO lead_links (projectId, sessionId, leadProjectId, leadSessionId, createdAt, updatedAt) \
             VALUES (?1, ?2, ?1, ?3, '2026-12-27T00:03:00.000Z', '2026-12-27T00:03:00.000Z')",
            params![pid, g3, g2],
        )
        .expect("insert lead_link");
    }
    let after_lead = read_cached(&state);
    assert_eq!(
        find_session(&after_lead.snapshot(false), &g3)["leadSessionId"],
        json!(g2)
    );
    {
        let db = open_gxserver_database(&state.paths).expect("open db");
        db.execute(
            "INSERT INTO subworker_links (serverId, projectId, sessionId, openerProjectId, openerSessionId, title, state, createdAt, updatedAt) \
             VALUES ('', ?1, ?2, ?1, ?3, 'Sub', 'working', '2026-12-27T00:03:00.000Z', '2026-12-27T00:03:00.000Z')",
            params![pid, g4, g2],
        )
        .expect("insert subworker_link");
    }
    let after_subworker = read_cached(&state);
    assert_eq!(
        find_session(&after_subworker.snapshot(false), &g4)["isSubworker"],
        json!(true)
    );

    // 10. Projects (`projects` name/pin update without broadcasting)
    {
        let db = open_gxserver_database(&state.paths).expect("open db");
        db.execute(
            "UPDATE projects SET name = 'Alpha Renamed', isPinned = 1, updatedAt = '2026-12-27T00:04:00.000Z' WHERE projectId = ?1",
            [pid.as_str()],
        )
        .expect("update project");
    }
    let after_project = read_cached(&state);
    assert_eq!(
        after_project.snapshot(false)["projects"][0]["title"],
        json!("Alpha Renamed")
    );
    assert_eq!(
        after_project.snapshot(false)["projects"][0]["isPinned"],
        json!(true)
    );

    // 11. Metadata overlays (`customSessionTags`, `closeAfterDoneSessions`, and in-memory
    // Close After Done deadline step with RAII cleanup guard!)
    {
        let db = open_gxserver_database(&state.paths).expect("open db");
        db.execute(
            "INSERT INTO metadata (key, value, updatedAt) \
             VALUES ('customSessionTags', ?1, '2026-12-27T00:05:00.000Z') \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
            [json!({
                "order": ["custom-speed"],
                "tags": {
                    "custom-speed": { "id": "custom-speed", "name": "Speed", "icon": "bolt", "color": "#59d9ff" }
                }
            })
            .to_string()],
        )
        .expect("write customSessionTags");
    }
    let after_tags = read_cached(&state);
    assert_eq!(
        after_tags.snapshot(false)["customSessionTags"]["order"],
        json!(["custom-speed"])
    );
    {
        let db = open_gxserver_database(&state.paths).expect("open db");
        db.execute(
            "INSERT INTO metadata (key, value, updatedAt) \
             VALUES ('closeAfterDoneSessions', ?1, '2026-12-27T00:05:00.000Z') \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
            [json!([{ "projectId": pid, "sessionId": g2 }]).to_string()],
        )
        .expect("write closeAfterDoneSessions");
    }
    let after_cad = read_cached(&state);
    assert_eq!(
        find_session(&after_cad.snapshot(false), &g2)["closeAfterDone"],
        json!(true)
    );
    assert!(find_session(&after_cad.snapshot(false), &g2)
        .get("closeAfterDoneDeadlineAt")
        .is_none());
    {
        let cad_guard = CloseAfterDoneGuard {
            key: (pid.clone(), g2.clone()),
        };
        assert_eq!(
            crate::close_after_done::step(&cad_guard.key, true, 1_700_000_000_000),
            crate::close_after_done::CountdownStep::Changed
        );
        let after_cad_deadline = read_cached(&state);
        assert!(find_session(&after_cad_deadline.snapshot(false), &g2)
            .get("closeAfterDoneDeadlineAt")
            .is_some());
    }

    // 12. `secret_requests` in-memory overlay (`create`, `put_away`, `answer`, `cancel`, and
    // `settle` expiry) must invalidate `awaitingApproval` and `waitSnoozed` immediately without
    // any DB write or event hub broadcast.
    {
        let mut secrets_guard = SecretRequestGuard::new();
        let before_secret = read_cached(&state);
        assert!(find_session(&before_secret.snapshot(false), &g2)
            .get("awaitingApproval")
            .is_none());
        assert!(find_session(&before_secret.snapshot(false), &g2)
            .get("waitSnoozed")
            .is_none());

        let created = crate::secret_requests::create(NewSecretRequest {
            project_id: pid.clone(),
            session_id: g2.clone(),
            forwarded_to: Some(ForwardedSecretTarget {
                coordinator_project_id: pid.clone(),
                coordinator_session_id: g1.clone(),
                thread_title: "Helper".to_string(),
                global_ref: format!("S7k:{pid}:{g2}"),
                dismissed_at_ms: None,
            }),
            label: "API Token 1".to_string(),
            reason: "Needed for deploy".to_string(),
            placeholder: None,
            accepts_reference: false,
            timeout: Duration::from_secs(60),
            ask_again: true,
        })
        .expect("create secret request 1");
        secrets_guard.track(created.id.clone());

        let after_secret_create = read_cached(&state);
        assert_eq!(
            find_session(&after_secret_create.snapshot(false), &g2)["awaitingApproval"],
            json!(true)
        );
        assert!(find_session(&after_secret_create.snapshot(false), &g2)
            .get("waitSnoozed")
            .is_none());

        assert!(crate::secret_requests::put_away(
            &created.id,
            &(pid.clone(), g1.clone()),
            true
        ));
        let after_put_away = read_cached(&state);
        assert_eq!(
            find_session(&after_put_away.snapshot(false), &g2)["waitSnoozed"],
            json!(true)
        );

        assert!(crate::secret_requests::put_away(
            &created.id,
            &(pid.clone(), g1.clone()),
            false
        ));
        let after_unput_away = read_cached(&state);
        assert!(find_session(&after_unput_away.snapshot(false), &g2)
            .get("waitSnoozed")
            .is_none());

        crate::secret_requests::answer(&state.paths, &pid, &g2, &created.id, SecretAnswer::Decline)
            .expect("decline secret request 1");
        let after_secret_answer = read_cached(&state);
        assert!(find_session(&after_secret_answer.snapshot(false), &g2)
            .get("awaitingApproval")
            .is_none());

        // Cancel path
        let created2 = crate::secret_requests::create(NewSecretRequest {
            project_id: pid.clone(),
            session_id: g2.clone(),
            forwarded_to: None,
            label: "API Token 2".to_string(),
            reason: "Needed for cancel test".to_string(),
            placeholder: None,
            accepts_reference: false,
            timeout: Duration::from_secs(60),
            ask_again: true,
        })
        .expect("create secret request 2");
        secrets_guard.track(created2.id.clone());
        assert_eq!(
            find_session(&read_cached(&state).snapshot(false), &g2)["awaitingApproval"],
            json!(true)
        );
        assert!(crate::secret_requests::cancel(&created2.id));
        assert!(find_session(&read_cached(&state).snapshot(false), &g2)
            .get("awaitingApproval")
            .is_none());

        // `settle()` expiry path (expires in memory on read without any broadcast)
        let created3 = crate::secret_requests::create(NewSecretRequest {
            project_id: pid.clone(),
            session_id: g2.clone(),
            forwarded_to: None,
            label: "API Token 3".to_string(),
            reason: "Needed for settle expiry test".to_string(),
            placeholder: None,
            accepts_reference: false,
            timeout: Duration::from_secs(60),
            ask_again: true,
        })
        .expect("create secret request 3");
        secrets_guard.track(created3.id.clone());
        assert_eq!(
            find_session(&read_cached(&state).snapshot(false), &g2)["awaitingApproval"],
            json!(true)
        );
        crate::secret_requests::expire_for_tests(&created3.id);
        let _ = crate::secret_requests::has_any_pending();
        assert!(
            find_session(&read_cached(&state).snapshot(false), &g2)
                .get("awaitingApproval")
                .is_none(),
            "settle() expiring a pending secret request must invalidate snapshot cache immediately"
        );
    }

    // 13. `autopilot` overlay (`update_config`, `note_user_interrupt`, `note_left_for_user`,
    // `clear_left_for_user`) must invalidate `attention.alerts` and `stuckHandledBy` immediately
    // without touching any other test's sessions (scoped strictly to `Scope::Sessions` on `g5`).
    {
        let approval_prompt = json!({
            "kind": "approval",
            "tool": "Bash",
            "summary": "cargo test",
        })
        .to_string();
        {
            let db = open_gxserver_database(&state.paths).expect("open db");
            db.execute(
                "INSERT INTO sessions (projectId, sessionId, kind, title, lifecycleState, \
                 providerStateJson, zmxName, cwd, agentId, launchSettingsJson, runtimeSettingsJson, \
                 createdAt, updatedAt, lastActiveAt) \
                 VALUES (?1, ?2, 'agent', 'Autopilot Target', 'running', \
                 '{\"lifecycleState\":\"exists\",\"provider\":\"zmx\"}', ?3, '/tmp', 'claude', \
                 '{}', ?4, '2026-12-27T00:06:00.000Z', '2026-12-27T00:06:00.000Z', '2026-12-27T00:06:00.000Z')",
                params![
                    pid,
                    g5,
                    format!("S7k-{pid}-{g5}"),
                    json!({
                        "activity": "attention",
                        "agentActivity": {
                            "activity": "attention",
                            "attentionSource": "permissionPrompt",
                            "attentionEventId": format!("attn-{g5}-1"),
                            "lastChangedAt": "2026-12-27T00:06:00.000Z",
                            "sessionChatPrompt": approval_prompt,
                        },
                    })
                    .to_string(),
                ],
            )
            .expect("insert G5");
        }
        let _autopilot_guard = AutopilotGuard {
            paths: state.paths.clone(),
            previous: crate::autopilot::current(),
            session: (pid.clone(), g5.clone()),
        };

        // Mark G5 stuck via single-session test helper so `stuckHandledBy` is exercised too.
        crate::coordinators::set_session_quiet_for_test(
            crate::coordinators::QuietOwner::Sessions,
            (pid.clone(), g5.clone()),
            Some(crate::coordinators::SessionQuiet {
                last_output_at: Some(1_700_000_000_000),
                quiet_since: 1_700_000_000_000,
                stalled: true,
                stuck: true,
            }),
        );

        let before_ap = read_cached(&state);
        assert_eq!(
            find_session(&before_ap.snapshot(false), &g5)["attention"]["alerts"],
            json!(true)
        );
        assert!(find_session(&before_ap.snapshot(false), &g5)
            .get("stuckHandledBy")
            .is_none());

        // `update_config` enabling Autopilot on `(pid, g5)` only
        crate::autopilot::update_config(&state.paths, |cfg| {
            cfg.enabled = true;
            cfg.scope = Scope::Sessions;
            cfg.tier = Tier::Everything;
            cfg.answer_approvals = true;
            cfg.set_session(&pid, None, &g5, true);
        })
        .expect("enable autopilot for G5");

        let after_ap_enable = read_cached(&state);
        assert_eq!(
            find_session(&after_ap_enable.snapshot(false), &g5)["attention"]["alerts"],
            json!(false),
            "autopilot::update_config must immediately suppress approval alert in snapshot"
        );
        assert_eq!(
            find_session(&after_ap_enable.snapshot(false), &g5)["stuckHandledBy"],
            json!("autopilot"),
            "autopilot::update_config must immediately publish stuckHandledBy in snapshot"
        );

        // `note_left_for_user` / `clear_left_for_user`
        crate::autopilot::note_left_for_user(&pid, &g5);
        let after_left = read_cached(&state);
        assert!(
            find_session(&after_left.snapshot(false), &g5)
                .get("stuckHandledBy")
                .is_none(),
            "autopilot::note_left_for_user must clear stuckHandledBy immediately"
        );

        crate::autopilot::clear_left_for_user(&pid, &g5);
        let after_cleared = read_cached(&state);
        assert_eq!(
            find_session(&after_cleared.snapshot(false), &g5)["stuckHandledBy"],
            json!("autopilot"),
            "autopilot::clear_left_for_user must restore stuckHandledBy immediately"
        );

        // `note_user_interrupt`
        crate::autopilot::note_user_interrupt(&pid, &g5);
        let after_interrupt = read_cached(&state);
        assert_eq!(
            find_session(&after_interrupt.snapshot(false), &g5)["attention"]["alerts"],
            json!(true),
            "autopilot::note_user_interrupt must restore approval alert immediately"
        );
        assert!(
            find_session(&after_interrupt.snapshot(false), &g5)
                .get("stuckHandledBy")
                .is_none(),
            "autopilot::note_user_interrupt must clear stuckHandledBy immediately"
        );
    }
}

#[test]
fn uncommitted_writer_rollback_unpooled_reader_and_external_writer_stay_fresh() {
    let _module_guard = lock_module_tests();
    let (_temp, state, pid, g1, g2) = setup_snapshot_fixture("writers");
    let conv_g1 = format!("conv-{g1}");
    let db_path = {
        let db = open_gxserver_database(&state.paths).expect("open db");
        db.path().expect("db path").to_string()
    };
    let track = presentation_db_write_track(&db_path);

    // Warm the cache.
    let warmed = read_cached(&state);
    assert!(find_session(&warmed.snapshot(false), &g1)
        .get("stashedPromptCount")
        .is_none());

    // 1. Active uncommitted writer must suppress cache hit/admission so a concurrent WAL reader
    // never caches pre-commit rows under a post-write generation.
    {
        let writer = open_gxserver_database(&state.paths).expect("open writer");
        let tx = rusqlite::Transaction::new_unchecked(&writer, TransactionBehavior::Immediate)
            .expect("begin immediate");
        tx.execute(
            "INSERT INTO stashed_prompts (promptId, content, projectId, sessionId, agentSessionId, createdAt, updatedAt) \
             VALUES ('sp-tx', 'in flight', ?1, ?2, ?3, '2026-12-27T00:01:00.000Z', '2026-12-27T00:01:00.000Z')",
            params![pid, g1, conv_g1],
        )
        .expect("insert uncommitted");
        assert!(track.active_writers() >= 1);

        let reader = open_gxserver_database(&state.paths).expect("open reader");
        assert!(
            presentation_snapshot_cache_key(
                &reader,
                &state.metadata.server_id,
                1,
                None,
                false,
                false,
                0
            )
            .0
            .is_none(),
            "cache key must be None while a presentation writer is active"
        );
        let mid = read_cached_full_presentation_snapshot_in_sequence(
            &state,
            &reader,
            state.metadata.server_id.as_str(),
        )
        .expect("mid-tx snapshot");
        assert!(find_session(&mid.snapshot(false), &g1)
            .get("stashedPromptCount")
            .is_none());
        drop(reader);

        tx.commit().expect("commit");
    }
    assert_eq!(track.active_writers(), 0);
    let after_commit = read_cached(&state);
    assert_eq!(
        find_session(&after_commit.snapshot(false), &g1)["stashedPromptCount"],
        json!(1)
    );

    // 2. Rolled-back writer must release active_writers cleanly (never leak).
    {
        let writer = open_gxserver_database(&state.paths).expect("open writer");
        let tx = rusqlite::Transaction::new_unchecked(&writer, TransactionBehavior::Immediate)
            .expect("begin immediate");
        tx.execute(
            "INSERT INTO stashed_prompts (promptId, content, projectId, sessionId, agentSessionId, createdAt, updatedAt) \
             VALUES ('sp-rb', 'rolled back', ?1, ?2, ?3, '2026-12-27T00:01:00.000Z', '2026-12-27T00:01:00.000Z')",
            params![pid, g1, conv_g1],
        )
        .expect("insert before rollback");
        assert!(track.active_writers() >= 1);
        tx.rollback().expect("rollback");
    }
    assert_eq!(
        track.active_writers(),
        0,
        "rollback must clear presentation_active_writers"
    );

    // 3. Same-connection autocommit write read BEFORE dropping the connection must still see the
    // new row immediately (no stale cache hit).
    {
        let db = open_gxserver_database(&state.paths).expect("open db");
        let _ = read_cached_full_presentation_snapshot_in_sequence(
            &state,
            &db,
            state.metadata.server_id.as_str(),
        )
        .expect("warm on db");
        db.execute(
            "INSERT INTO stashed_prompts (promptId, content, projectId, sessionId, agentSessionId, createdAt, updatedAt) \
             VALUES ('sp-same-conn', 'same conn', ?1, ?2, ?3, '2026-12-27T00:01:00.000Z', '2026-12-27T00:01:00.000Z')",
            params![pid, g1, conv_g1],
        )
        .expect("insert on same conn");
        let same_conn_snap = read_cached_full_presentation_snapshot_in_sequence(
            &state,
            &db,
            state.metadata.server_id.as_str(),
        )
        .expect("snapshot on same conn");
        assert_eq!(
            find_session(&same_conn_snap.snapshot(false), &g1)["stashedPromptCount"],
            json!(2)
        );
    }

    // 4. Unpooled reader (`Connection::open`) must bypass the cache.
    {
        let unpooled = Connection::open(&state.paths.state_db_file).expect("open unpooled");
        assert!(
            presentation_snapshot_cache_key(
                &unpooled,
                &state.metadata.server_id,
                1,
                None,
                false,
                false,
                0
            )
            .0
            .is_none(),
            "unpooled connections must not read or populate the shared snapshot cache"
        );
    }

    // 5. External / unpooled writer while the pool is idle must invalidate the cached snapshot
    // immediately via DbFileStamp mismatch when any_pooled_write_gen has not moved.
    let before_external = read_cached(&state);
    assert_eq!(
        find_session(&before_external.snapshot(false), &g1)["stashedPromptCount"],
        json!(2)
    );
    {
        let external = Connection::open(&state.paths.state_db_file).expect("open external");
        external
            .execute(
                "INSERT INTO stashed_prompts (promptId, content, projectId, sessionId, agentSessionId, createdAt, updatedAt) \
                 VALUES ('sp-ext', 'external writer', ?1, ?2, ?3, '2026-12-27T00:01:00.000Z', '2026-12-27T00:01:00.000Z')",
                params![pid, g1, conv_g1],
            )
            .expect("external insert");
    }
    let after_external = read_cached(&state);
    assert_eq!(
        find_session(&after_external.snapshot(false), &g1)["stashedPromptCount"],
        json!(3),
        "external/unpooled write while idle must invalidate snapshot cache immediately"
    );

    // 6. External DbFileStamp mismatch must EVICT the stale entry immediately so a subsequent
    // unrelated pooled WAL write (advancing any_pooled_write_gen before any replacement build
    // runs) can NEVER resurrect the already-proven-stale entry.
    let (key_before_ext, any_before_ext, stamp_before_ext) = (0..10)
        .find_map(|_| {
            let _warmed = read_cached(&state);
            let (key, any_gen) = current_cache_key(&state);
            let stamp = DbFileStamp::read(&db_path);
            get_cached_presentation_snapshot(&key, any_gen).map(|_| (key, any_gen, stamp))
        })
        .expect("warm cache hit before external write");
    {
        let external = Connection::open(&state.paths.state_db_file).expect("open external 2");
        external
            .execute(
                "INSERT INTO stashed_prompts (promptId, content, projectId, sessionId, agentSessionId, createdAt, updatedAt) \
                 VALUES ('sp-ext-evict', 'external evict', ?1, ?2, ?3, '2026-12-27T00:01:00.000Z', '2026-12-27T00:01:00.000Z')",
                params![pid, g1, conv_g1],
            )
            .expect("external insert 2");
    }
    assert_ne!(DbFileStamp::read(&db_path), stamp_before_ext);
    // Cache-only probe (no replacement build): detects DbFileStamp mismatch and MUST evict entry.
    assert!(
        get_cached_presentation_snapshot(&key_before_ext, any_before_ext).is_none(),
        "external write must miss on DbFileStamp mismatch"
    );
    // Now advance any_pooled_write_gen via an unrelated pooled WAL write without rebuilding.
    {
        let db = open_gxserver_database(&state.paths).expect("open db");
        db.execute(
            "INSERT INTO session_handovers \
             (handoverId, fromProjectId, fromSessionId, toProjectId, toSessionId, fromAgent, toAgent, mode, createdAt) \
             VALUES ('ho-after-evict', ?1, ?2, ?1, ?3, 'claude', 'claude', 'new_session', '2026-12-27T00:03:00.000Z')",
            params![pid, g1, g2],
        )
        .expect("unrelated pooled write after evict");
    }
    let (key_after_unrelated, any_after_unrelated) = current_cache_key(&state);
    assert!(any_after_unrelated > any_before_ext);
    assert_eq!(
        key_before_ext.presentation_db_write_gen(),
        key_after_unrelated.presentation_db_write_gen()
    );
    assert!(
        get_cached_presentation_snapshot(&key_after_unrelated, any_after_unrelated).is_none(),
        "proven-stale entry evicted on DbFileStamp mismatch must NOT resurrect after unrelated pooled write"
    );
    let rebuilt = read_cached(&state);
    assert_eq!(
        find_session(&rebuilt.snapshot(false), &g1)["stashedPromptCount"],
        json!(4)
    );
}
