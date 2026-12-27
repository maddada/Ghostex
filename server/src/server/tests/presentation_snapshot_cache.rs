use super::*;
use crate::paths::get_gxserver_paths;
use crate::presentation::{
    is_presentation_snapshot_table, presentation_db_write_track, presentation_snapshot_cache_key,
    DbFileStamp,
};
use crate::storage::open_gxserver_database;
use rusqlite::{params, Connection, TransactionBehavior};
use serde_json::{json, Value};

fn setup_snapshot_fixture() -> (tempfile::TempDir, Arc<AppState>) {
    let temp = tempfile::tempdir().expect("tempdir");
    let project_dir = temp.path().join("workspace");
    std::fs::create_dir_all(&project_dir).expect("project dir");
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let state = test_app_state(paths);
    {
        let db = open_gxserver_database(&state.paths).expect("open db");
        db.execute(
            "INSERT INTO projects (projectId, name, path, createdAt, updatedAt) \
             VALUES ('P1', 'Alpha', ?1, '2026-12-27T00:00:00.000Z', '2026-12-27T00:00:00.000Z')",
            [project_dir.to_string_lossy().as_ref()],
        )
        .expect("insert project");
        db.execute(
            "INSERT INTO sessions (projectId, sessionId, kind, title, lifecycleState, \
             providerStateJson, zmxName, cwd, agentId, launchSettingsJson, runtimeSettingsJson, \
             createdAt, updatedAt, lastActiveAt) \
             VALUES ('P1', 'G1', 'agent', 'Primary', 'running', \
             '{\"lifecycleState\":\"exists\",\"provider\":\"zmx\"}', 'S7k-P1-G1', ?1, 'claude', \
             '{}', ?2, '2026-12-27T00:00:00.000Z', '2026-12-27T00:00:00.000Z', \
             '2026-12-27T00:00:00.000Z')",
            params![
                project_dir.to_string_lossy().as_ref(),
                json!({
                    "agentSessionId": "conv-g1",
                    "agentActivity": {
                        "activity": "attention",
                        "attentionSource": "turnComplete",
                        "attentionEventId": "attn-g1-1",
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
             VALUES ('P1', 'G2', 'agent', 'Helper', 'running', \
             '{\"lifecycleState\":\"exists\",\"provider\":\"zmx\"}', 'S7k-P1-G2', ?1, 'claude', \
             '{}', '{}', '2026-12-27T00:00:01.000Z', '2026-12-27T00:00:01.000Z', \
             '2026-12-27T00:00:01.000Z')",
            [project_dir.to_string_lossy().as_ref()],
        )
        .expect("insert session G2");
    }
    (temp, state)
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

#[test]
fn unrelated_wal_writes_do_not_invalidate_presentation_snapshot_cache() {
    let (_temp, state) = setup_snapshot_fixture();
    let db_path = {
        let db = open_gxserver_database(&state.paths).expect("open db");
        db.path().expect("db path").to_string()
    };

    // Unrelated WAL writes must never bump the per-DB presentation write generation or miss the
    // snapshot cache (retrying only if a parallel unit test in the same process bumped a shared
    // in-memory overlay during the brief assertion window).
    let mut verified = false;
    for _ in 0..5 {
        let before = read_cached(&state);
        let key_before = {
            let db = open_gxserver_database(&state.paths).expect("open db");
            let rev = crate::presentation::read_presentation_revision(&db).expect("rev");
            presentation_snapshot_cache_key(
                &db,
                &state.metadata.server_id,
                rev,
                None,
                false,
                false,
                state.event_hub.presentation_change_count(),
            )
            .0
            .expect("cache key before")
        };
        let stamp_before = DbFileStamp::read(&db_path);
        let track = presentation_db_write_track(&db_path);
        let any_before = track.any_pooled_write_gen();

        // Write to a broad set of non-presentation tables via pooled connections (simulating
        // active chat streaming, message numbering, send ledgers, deliveries, handovers,
        // automations, and user data) plus a WAL checkpoint that rewrites both DB and WAL files.
        {
            let db = open_gxserver_database(&state.paths).expect("open db");
            let nonce = any_before;
            db.execute(
                "INSERT INTO session_chat_resources \
                 (projectId, sessionId, entriesJson, pagesJson, entryCount, updatedAt) \
                 VALUES ('P1', 'G1', '[]', '[]', ?1, '2026-12-27T00:01:00.000Z') \
                 ON CONFLICT(projectId, sessionId) DO UPDATE SET entryCount = excluded.entryCount",
                [nonce as i64],
            )
            .expect("write session_chat_resources");
            db.execute(
                "INSERT INTO chat_message_numbers \
                 (projectId, sessionId, number, messageId, sentAt, textHash, quote, lineCount, charCount, createdAt) \
                 VALUES ('P1', 'G1', ?1, ?2, 1000, 'abc', 'hi', 1, 2, '2026-12-27T00:01:00.000Z')",
                params![nonce as i64, format!("msg-{nonce}")],
            )
            .expect("write chat_message_numbers");
            db.execute(
                "INSERT INTO agent_message_deliveries \
                 (senderProjectId, senderSessionId, sendRequestId, projectId, sessionId, needles, sentAtMs, state, updatedAtMs) \
                 VALUES ('P1', 'G1', ?1, 'P1', 'G2', '[]', 1000, 'delivered', 1001)",
                [format!("req-deliv-{nonce}")],
            )
            .expect("write agent_message_deliveries");
            db.execute(
                "INSERT INTO session_chat_send_requests \
                 (projectId, sessionId, sendRequestId, endpoint, state, needles, createdAtMs, updatedAtMs) \
                 VALUES ('P1', 'G1', ?1, 'sendSessionChatMessage', 'sent', '[]', 1000, 1001)",
                [format!("req-send-{nonce}")],
            )
            .expect("write session_chat_send_requests");
            db.execute(
                "INSERT INTO session_handovers \
                 (handoverId, fromProjectId, fromSessionId, toProjectId, toSessionId, fromAgent, toAgent, mode, createdAt) \
                 VALUES (?1, 'P1', 'G1', 'P1', 'G2', 'claude', 'claude', 'new_session', '2026-12-27T00:01:00.000Z')",
                [format!("ho-{nonce}")],
            )
            .expect("write session_handovers");
            db.execute(
                "INSERT INTO app_user_data (itemKind, itemId, content, title, createdAt, updatedAt) \
                 VALUES ('pinnedPrompt', ?1, 'hello', 't', '2026-12-27T00:01:00.000Z', '2026-12-27T00:01:00.000Z')",
                [format!("pp-{nonce}")],
            )
            .expect("write app_user_data");
            db.execute(
                "INSERT INTO automations (automationId, projectId, agentId, name, prompt, enabled, scheduleJson, executionModeJson, createdAt, updatedAt) \
                 VALUES (?1, 'P1', 'claude', 'Check', 'run', 0, '{}', '{}', '2026-12-27T00:01:00.000Z', '2026-12-27T00:01:00.000Z')",
                [format!("auto-{nonce}")],
            )
            .expect("write automations");
            db.execute(
                "INSERT INTO automation_runs (runId, automationId, projectId, status, createdAt, updatedAt) \
                 VALUES (?1, ?2, 'P1', 'no_findings', '2026-12-27T00:01:00.000Z', '2026-12-27T00:01:00.000Z')",
                params![format!("run-{nonce}"), format!("auto-{nonce}")],
            )
            .expect("write automation_runs");
            db.execute(
                "INSERT INTO work_ticket_titles (workspaceId, sourceId, ticketId, title, updatedAt) \
                 VALUES ('personal', 'github', ?1, 'Speed', '2026-12-27T00:01:00.000Z')",
                [format!("T-{nonce}")],
            )
            .expect("write work_ticket_titles");
            db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
                .expect("wal checkpoint");
        }

        // Also broadcast high-frequency events excluded from `presentation_changes`.
        state
            .event_hub
            .broadcast(json!({ "type": "sessionChatDelta", "sessionId": "G1" }));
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

        let key_after = {
            let db = open_gxserver_database(&state.paths).expect("open db");
            let rev = crate::presentation::read_presentation_revision(&db).expect("rev");
            presentation_snapshot_cache_key(
                &db,
                &state.metadata.server_id,
                rev,
                None,
                false,
                false,
                state.event_hub.presentation_change_count(),
            )
            .0
            .expect("cache key after")
        };
        assert_eq!(
            key_before.presentation_db_write_gen(),
            key_after.presentation_db_write_gen(),
            "unrelated WAL writes must not bump presentation_db_write_gen"
        );
        if key_before.overlays() != key_after.overlays() {
            continue;
        }
        assert_eq!(key_before, key_after);
        let after = read_cached(&state);
        assert!(
            Arc::ptr_eq(&before.snapshot(false), &after.snapshot(false)),
            "read_cached_full_presentation_snapshot_in_sequence must hit cache across unrelated WAL writes"
        );
        verified = true;
        break;
    }
    assert!(verified, "failed to observe stable overlays across retries");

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
    let (_temp, state) = setup_snapshot_fixture();
    let initial = read_cached(&state);
    assert!(find_session(&initial.snapshot(false), "G1")
        .get("queuedPromptCount")
        .is_none());

    // 1. Queued prompt (`session_chat_queued_prompts`)
    {
        let db = open_gxserver_database(&state.paths).expect("open db");
        db.execute(
            "INSERT INTO session_chat_queued_prompts \
             (promptId, projectId, sessionId, position, text, state, createdAt, updatedAt) \
             VALUES ('qp-1', 'P1', 'G1', 1, 'next step', 'queued', '2026-12-27T00:01:00.000Z', '2026-12-27T00:01:00.000Z')",
            [],
        )
        .expect("insert queued prompt");
    }
    let after_queue = read_cached(&state);
    assert!(!Arc::ptr_eq(
        &initial.snapshot(false),
        &after_queue.snapshot(false)
    ));
    assert_eq!(
        find_session(&after_queue.snapshot(false), "G1")["queuedPromptCount"],
        json!(1)
    );

    // 2. Composer draft (`session_chat_drafts`)
    {
        let db = open_gxserver_database(&state.paths).expect("open db");
        db.execute(
            "INSERT INTO session_chat_drafts (projectId, sessionId, content, originClientId, updatedAt) \
             VALUES ('P1', 'G1', 'unsent text', 'c1', '2026-12-27T00:01:00.000Z')",
            [],
        )
        .expect("insert draft");
    }
    let after_draft = read_cached(&state);
    assert_eq!(
        find_session(&after_draft.snapshot(false), "G1")["hasComposerDraft"],
        json!(true)
    );

    // 3. Stashed prompt (`stashed_prompts`)
    {
        let db = open_gxserver_database(&state.paths).expect("open db");
        db.execute(
            "INSERT INTO stashed_prompts (promptId, content, projectId, sessionId, agentSessionId, createdAt, updatedAt) \
             VALUES ('sp-1', 'keep this', 'P1', 'G1', 'conv-g1', '2026-12-27T00:01:00.000Z', '2026-12-27T00:01:00.000Z')",
            [],
        )
        .expect("insert stashed prompt");
    }
    let after_stash = read_cached(&state);
    assert_eq!(
        find_session(&after_stash.snapshot(false), "G1")["stashedPromptCount"],
        json!(1)
    );

    // 4. Session agent note (`session_agent_notes`)
    {
        let db = open_gxserver_database(&state.paths).expect("open db");
        db.execute(
            "INSERT INTO session_agent_notes (agentSessionId, note, projectId, sessionId, createdAt, updatedAt) \
             VALUES ('conv-g1', 'important note', 'P1', 'G1', '2026-12-27T00:01:00.000Z', '2026-12-27T00:01:00.000Z')",
            [],
        )
        .expect("insert agent note");
    }
    let after_note = read_cached(&state);
    assert_eq!(
        find_session(&after_note.snapshot(false), "G1")["sessionNote"],
        json!("important note")
    );

    // 5. Notification feed (`notification_feed`) — even when `notificationFeedChanged` (which is
    // excluded from `presentation_changes`) is broadcast, `attention.notificationId` updates!
    {
        let db = open_gxserver_database(&state.paths).expect("open db");
        db.execute(
            "INSERT INTO notification_feed \
             (id, projectId, sessionId, kind, title, subtitle, body, attentionEventId, createdAt) \
             VALUES ('notif-1', 'P1', 'G1', 'finished', 'Done', '', '', 'attn-g1-1', '2026-12-27T00:01:00.000Z')",
            [],
        )
        .expect("insert notification_feed");
    }
    state
        .event_hub
        .broadcast(json!({ "type": "notificationFeedChanged" }));
    let after_notif = read_cached(&state);
    assert_eq!(
        find_session(&after_notif.snapshot(false), "G1")["attention"]["notificationId"],
        json!("notif-1")
    );

    // 6. Delayed send (`delayed_sends`)
    {
        let db = open_gxserver_database(&state.paths).expect("open db");
        db.execute(
            "INSERT INTO delayed_sends \
             (projectId, sessionId, trigger, state, createdAt, updatedAt) \
             VALUES ('P1', 'G1', 'agentStops', 'armed', '2026-12-27T00:01:00.000Z', '2026-12-27T00:01:00.000Z')",
            [],
        )
        .expect("insert delayed_sends");
    }
    let after_delayed = read_cached(&state);
    assert_eq!(
        find_session(&after_delayed.snapshot(false), "G1")["sendWhenAgentStopsActive"],
        json!(true)
    );

    // 7. Coordinators, coordinator_threads, coordinator_work_items, coordinator_remote_threads,
    // and in-memory remote_background overlay!
    {
        let db = open_gxserver_database(&state.paths).expect("open db");
        db.execute(
            "INSERT INTO coordinators (projectId, sessionId, goal, instructions, memoryJson, createdAt, updatedAt) \
             VALUES ('P1', 'G1', 'Ship fast', '', '[]', '2026-12-27T00:01:00.000Z', '2026-12-27T00:01:00.000Z')",
            [],
        )
        .expect("insert coordinator");
    }
    let after_coord = read_cached(&state);
    assert_eq!(
        find_session(&after_coord.snapshot(false), "G1")["coordinatorRole"],
        json!("coordinator")
    );
    {
        let db = open_gxserver_database(&state.paths).expect("open db");
        db.execute(
            "INSERT INTO coordinator_threads \
             (projectId, sessionId, coordinatorProjectId, coordinatorSessionId, task, createdAt, updatedAt) \
             VALUES ('P1', 'G2', 'P1', 'G1', 'subtask', '2026-12-27T00:01:00.000Z', '2026-12-27T00:01:00.000Z')",
            [],
        )
        .expect("insert coordinator_thread");
    }
    let after_thread = read_cached(&state);
    assert_eq!(
        find_session(&after_thread.snapshot(false), "G2")["coordinatorSessionId"],
        json!("G1")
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
        crate::coordinators::write_work_item(&db, &("P1".into(), "G1".into()), &item)
            .expect("write work item");
    }
    let after_work_item = read_cached(&state);
    assert_eq!(
        find_session(&after_work_item.snapshot(false), "G1")["pendingQuestionCount"],
        json!(1)
    );
    let remote_key = ("S9r".to_string(), "P9".to_string(), "G9".to_string());
    {
        let db = open_gxserver_database(&state.paths).expect("open db");
        db.execute(
            "INSERT INTO coordinator_remote_threads \
             (serverId, projectId, sessionId, coordinatorProjectId, coordinatorSessionId, task, title, lastState, createdAt, updatedAt) \
             VALUES ('S9r', 'P9', 'G9', 'P1', 'G1', 'remote task', 'Remote', 'working', '2026-12-27T00:01:00.000Z', '2026-12-27T00:01:00.000Z')",
            [],
        )
        .expect("insert remote thread");
    }
    let after_remote = read_cached(&state);
    assert_eq!(
        find_session(&after_remote.snapshot(false), "G1")["coordinatorRemoteThreads"][0]
            ["sessionId"],
        json!("G9")
    );
    assert!(
        find_session(&after_remote.snapshot(false), "G1")["coordinatorRemoteThreads"][0]
            .get("backgroundWork")
            .is_none()
    );
    assert!(crate::coordinators::note_remote_thread_background(
        &remote_key,
        true
    ));
    let after_remote_bg = read_cached(&state);
    assert_eq!(
        find_session(&after_remote_bg.snapshot(false), "G1")["coordinatorRemoteThreads"][0]
            ["backgroundWork"],
        json!(true)
    );
    crate::coordinators::note_remote_thread_background(&remote_key, false);

    // 8. Fork families (`sessions` write without broadcasting)
    {
        let db = open_gxserver_database(&state.paths).expect("open db");
        db.execute(
            "INSERT INTO sessions (projectId, sessionId, kind, title, lifecycleState, \
             providerStateJson, zmxName, cwd, agentId, launchSettingsJson, runtimeSettingsJson, \
             restoredFromSessionId, createdAt, updatedAt, lastActiveAt) \
             VALUES ('P1', 'G3', 'agent', 'Fork Child', 'running', \
             '{\"lifecycleState\":\"exists\",\"provider\":\"zmx\"}', 'S7k-P1-G3', '/tmp', 'claude', \
             '{}', '{\"forkedFromSessionId\":\"G1\"}', 'G1', \
             '2026-12-27T00:02:00.000Z', '2026-12-27T00:02:00.000Z', '2026-12-27T00:02:00.000Z')",
            [],
        )
        .expect("insert forked session G3");
    }
    let after_fork = read_cached(&state);
    assert_eq!(
        find_session(&after_fork.snapshot(false), "G3")["forkedFromSessionId"],
        json!("G1")
    );
    assert_eq!(
        find_session(&after_fork.snapshot(false), "G1")["forkBranchCount"],
        json!(2)
    );

    // 9. Lead links (`lead_links`) and Subworker links (`subworker_links`)
    {
        let db = open_gxserver_database(&state.paths).expect("open db");
        db.execute(
            "INSERT INTO sessions (projectId, sessionId, kind, title, lifecycleState, \
             providerStateJson, zmxName, cwd, agentId, launchSettingsJson, runtimeSettingsJson, \
             createdAt, updatedAt, lastActiveAt) \
             VALUES ('P1', 'G4', 'agent', 'Sub', 'running', \
             '{\"lifecycleState\":\"exists\",\"provider\":\"zmx\"}', 'S7k-P1-G4', '/tmp', 'claude', \
             '{}', '{}', '2026-12-27T00:03:00.000Z', '2026-12-27T00:03:00.000Z', '2026-12-27T00:03:00.000Z')",
            [],
        )
        .expect("insert G4");
        db.execute(
            "INSERT INTO lead_links (projectId, sessionId, leadProjectId, leadSessionId, createdAt, updatedAt) \
             VALUES ('P1', 'G3', 'P1', 'G2', '2026-12-27T00:03:00.000Z', '2026-12-27T00:03:00.000Z')",
            [],
        )
        .expect("insert lead_link");
    }
    let after_lead = read_cached(&state);
    assert_eq!(
        find_session(&after_lead.snapshot(false), "G3")["leadSessionId"],
        json!("G2")
    );
    {
        let db = open_gxserver_database(&state.paths).expect("open db");
        db.execute(
            "INSERT INTO subworker_links (serverId, projectId, sessionId, openerProjectId, openerSessionId, title, state, createdAt, updatedAt) \
             VALUES ('', 'P1', 'G4', 'P1', 'G2', 'Sub', 'working', '2026-12-27T00:03:00.000Z', '2026-12-27T00:03:00.000Z')",
            [],
        )
        .expect("insert subworker_link");
    }
    let after_subworker = read_cached(&state);
    assert_eq!(
        find_session(&after_subworker.snapshot(false), "G4")["isSubworker"],
        json!(true)
    );

    // 10. Projects (`projects` name/pin update without broadcasting)
    {
        let db = open_gxserver_database(&state.paths).expect("open db");
        db.execute(
            "UPDATE projects SET name = 'Alpha Renamed', isPinned = 1, updatedAt = '2026-12-27T00:04:00.000Z' WHERE projectId = 'P1'",
            [],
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
    // Close After Done deadline step!)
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
            [json!([{ "projectId": "P1", "sessionId": "G2" }]).to_string()],
        )
        .expect("write closeAfterDoneSessions");
    }
    let after_cad = read_cached(&state);
    assert_eq!(
        find_session(&after_cad.snapshot(false), "G2")["closeAfterDone"],
        json!(true)
    );
    assert!(find_session(&after_cad.snapshot(false), "G2")
        .get("closeAfterDoneDeadlineAt")
        .is_none());
    let cad_key = ("P1".to_string(), "G2".to_string());
    assert_eq!(
        crate::close_after_done::step(&cad_key, true, 1_700_000_000_000),
        crate::close_after_done::CountdownStep::Changed
    );
    let after_cad_deadline = read_cached(&state);
    assert!(find_session(&after_cad_deadline.snapshot(false), "G2")
        .get("closeAfterDoneDeadlineAt")
        .is_some());
    assert_eq!(
        crate::close_after_done::step(&cad_key, false, 1_700_000_001_000),
        crate::close_after_done::CountdownStep::Changed
    );
}

#[test]
fn uncommitted_writer_rollback_unpooled_reader_and_external_writer_stay_fresh() {
    let (_temp, state) = setup_snapshot_fixture();
    let db_path = {
        let db = open_gxserver_database(&state.paths).expect("open db");
        db.path().expect("db path").to_string()
    };
    let track = presentation_db_write_track(&db_path);

    // Warm the cache.
    let warmed = read_cached(&state);
    assert!(find_session(&warmed.snapshot(false), "G1")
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
             VALUES ('sp-tx', 'in flight', 'P1', 'G1', 'conv-g1', '2026-12-27T00:01:00.000Z', '2026-12-27T00:01:00.000Z')",
            [],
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
        assert!(find_session(&mid.snapshot(false), "G1")
            .get("stashedPromptCount")
            .is_none());
        drop(reader);

        tx.commit().expect("commit");
    }
    assert_eq!(track.active_writers(), 0);
    let after_commit = read_cached(&state);
    assert_eq!(
        find_session(&after_commit.snapshot(false), "G1")["stashedPromptCount"],
        json!(1)
    );

    // 2. Rolled-back writer must release active_writers cleanly (never leak).
    {
        let writer = open_gxserver_database(&state.paths).expect("open writer");
        let tx = rusqlite::Transaction::new_unchecked(&writer, TransactionBehavior::Immediate)
            .expect("begin immediate");
        tx.execute(
            "INSERT INTO stashed_prompts (promptId, content, projectId, sessionId, agentSessionId, createdAt, updatedAt) \
             VALUES ('sp-rb', 'rolled back', 'P1', 'G1', 'conv-g1', '2026-12-27T00:01:00.000Z', '2026-12-27T00:01:00.000Z')",
            [],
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
             VALUES ('sp-same-conn', 'same conn', 'P1', 'G1', 'conv-g1', '2026-12-27T00:01:00.000Z', '2026-12-27T00:01:00.000Z')",
            [],
        )
        .expect("insert on same conn");
        let same_conn_snap = read_cached_full_presentation_snapshot_in_sequence(
            &state,
            &db,
            state.metadata.server_id.as_str(),
        )
        .expect("snapshot on same conn");
        assert_eq!(
            find_session(&same_conn_snap.snapshot(false), "G1")["stashedPromptCount"],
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
        find_session(&before_external.snapshot(false), "G1")["stashedPromptCount"],
        json!(2)
    );
    {
        let external = Connection::open(&state.paths.state_db_file).expect("open external");
        external
            .execute(
                "INSERT INTO stashed_prompts (promptId, content, projectId, sessionId, agentSessionId, createdAt, updatedAt) \
                 VALUES ('sp-ext', 'external writer', 'P1', 'G1', 'conv-g1', '2026-12-27T00:01:00.000Z', '2026-12-27T00:01:00.000Z')",
                [],
            )
            .expect("external insert");
    }
    let after_external = read_cached(&state);
    assert_eq!(
        find_session(&after_external.snapshot(false), "G1")["stashedPromptCount"],
        json!(3),
        "external/unpooled write while idle must invalidate snapshot cache immediately"
    );
}
