//! After a server restart/update: a chat whose agent survived keeps going, while one whose daemon
//! died mid-turn settles to idle and marks the turn interrupted instead of staying on "Thinking...".

use std::collections::HashSet;

use super::limit_carry_on::Chat;
use super::*;

#[test]
fn presentation_activity_never_reports_working_when_sleeping_or_stopped() {
    let now = "2026-12-29T17:10:00.000Z";
    let base = |lifecycle: &str, provider: &str, activity: &str| {
        json!({
            "projectId": "P1",
            "sessionId": "G1",
            "kind": "agent",
            "lifecycleState": lifecycle,
            "providerState": { "provider": "zmx", "lifecycleState": provider },
            "runtimeSettings": {
                "sessionPersistenceProvider": "zmx",
                "agentActivity": {
                    "activity": activity,
                    "workingSource": "explicit",
                    "workingStartedAt": "2026-12-29T17:09:00.000Z",
                    "lastChangedAt": "2026-12-29T17:09:00.000Z"
                }
            }
        })
    };

    // Missing daemon turns a running row effectively sleeping: must not present as working.
    let missing_working = base("running", "missing", "working");
    assert_eq!(
        crate::presentation::effective_lifecycle_state(&missing_working),
        "sleeping"
    );
    assert_eq!(
        crate::presentation::presentation_activity(&missing_working, now),
        "idle"
    );
    assert_eq!(
        crate::presentation::session_effective_working_started_at(&missing_working, now),
        None
    );

    // Explicit sleeping / stopped rows also never present as working.
    let slept_working = base("sleeping", "missing", "working");
    assert_eq!(
        crate::presentation::presentation_activity(&slept_working, now),
        "idle"
    );
    let stopped_working = base("stopped", "missing", "working");
    assert_eq!(
        crate::presentation::presentation_activity(&stopped_working, now),
        "idle"
    );

    // Unread finished-turn attention remains visible when sleeping.
    let slept_attention = base("running", "missing", "attention");
    assert_eq!(
        crate::presentation::presentation_activity(&slept_attention, now),
        "attention"
    );

    // Running daemon still reports working and its workingStartedAt.
    let live_working = base("running", "exists", "working");
    assert_eq!(
        crate::presentation::presentation_activity(&live_working, now),
        "working"
    );
    assert_eq!(
        crate::presentation::session_effective_working_started_at(&live_working, now).as_deref(),
        Some("2026-12-29T17:09:00.000Z")
    );
}

#[tokio::test]
async fn startup_settles_dead_working_session_and_marks_turn_interrupted() {
    let dead = Chat::new("claude", json!({}));
    let db = open_gxserver_database(&dead.state.paths).unwrap();
    let repo = DomainRepository::new(&db, dead.state.metadata.server_id.as_str());

    // Create a second session (alive daemon) and a third (dead daemon, background-only working)
    // in the same project/DB.
    let alive_row = repo
        .create_session(
            &serde_json::from_value(json!({
                "projectId": dead.project,
                "kind": "agent",
                "agentId": "claude",
                "title": "Alive",
                "lifecycleState": "running",
            }))
            .unwrap(),
            false,
        )
        .unwrap();
    let alive_sid = alive_row["sessionId"].as_str().unwrap().to_string();
    let alive_zmx = alive_row["zmxName"].as_str().unwrap().to_string();

    let bg_row = repo
        .create_session(
            &serde_json::from_value(json!({
                "projectId": dead.project,
                "kind": "agent",
                "agentId": "claude",
                "title": "BgOnly",
                "lifecycleState": "running",
            }))
            .unwrap(),
            false,
        )
        .unwrap();
    let bg_sid = bg_row["sessionId"].as_str().unwrap().to_string();

    // Write a mid-turn Claude transcript ending on an unanswered user prompt.
    let tr_path = dead.state.paths.home_dir.join("dead-turn.jsonl");
    let ts_iso = "2026-12-29T17:00:00.000Z";
    std::fs::write(
        &tr_path,
        format!(
            "{}\n{}\n{}\n",
            json!({"type":"user","timestamp":ts_iso,"message":{"role":"user","content":"hello"}}),
            json!({"type":"assistant","timestamp":ts_iso,"message":{"role":"assistant","content":[{"type":"text","text":"hi"}]}}),
            json!({"type":"user","timestamp":ts_iso,"message":{"role":"user","content":"take your time"}}),
        ),
    )
    .unwrap();

    let working_activity = json!({
        "activity": "working",
        "workingSource": "explicit",
        "workingStartedAt": ts_iso,
        "lastChangedAt": ts_iso
    });
    for (sid, activity, tr) in [
        (
            &dead.session,
            working_activity.clone(),
            Some(tr_path.to_string_lossy().to_string()),
        ),
        (&alive_sid, working_activity.clone(), None),
        (
            &bg_sid,
            json!({
                "activity": "working",
                "workingSource": "explicit",
                "workingStartedAt": ts_iso,
                "backgroundOnlySince": ts_iso,
                "lastChangedAt": ts_iso,
                "userInterrupted": true
            }),
            None,
        ),
    ] {
        let mut runtime = json!({
            "sessionPersistenceProvider": "zmx",
            "nonCliMode": true,
            "acpMode": true,
            "acpFamily": "claude",
            "agentName": "claude",
            "agentActivity": activity
        });
        if let Some(path) = tr {
            runtime["agentSessionPath"] = json!(path);
        }
        let mut upd = serde_json::Map::new();
        upd.insert("projectId".into(), json!(dead.project));
        upd.insert("sessionId".into(), json!(sid));
        upd.insert("lifecycleState".into(), json!("running"));
        upd.insert(
            "providerState".into(),
            json!({"provider": "zmx", "lifecycleState": "exists"}),
        );
        upd.insert("runtimeSettings".into(), runtime);
        repo.update_session_for_lifecycle(&upd).unwrap();
    }
    drop(db);

    // Only `alive_zmx` is in live_daemons; `dead` and `bg` daemons died with the restart.
    let live: HashSet<String> = [alive_zmx].into_iter().collect();
    let cycled = HashSet::new();
    let settled = crate::server::session_state_sync::settle_interrupted_dead_sessions_at_startup(
        &dead.state.paths,
        dead.state.metadata.server_id.as_str(),
        Some(&live),
        &cycled,
    );
    assert_eq!(settled, 2, "dead mid-turn and dead bg-only sessions settle");

    // A second startup pass must be idempotent (no duplicate interrupted markers).
    let settled_again =
        crate::server::session_state_sync::settle_interrupted_dead_sessions_at_startup(
            &dead.state.paths,
            dead.state.metadata.server_id.as_str(),
            Some(&live),
            &cycled,
        );
    assert_eq!(settled_again, 0);

    // Dead mid-turn session: provider missing, activity idle, one interrupted-turn mark, and
    // readSessionChat reports working=false + lifecycle=interrupted + agentRestartedAt.
    let dead_stored = dead.stored();
    assert_eq!(
        dead_stored.pointer("/providerState/lifecycleState"),
        Some(&json!("missing"))
    );
    assert_eq!(
        dead_stored.pointer("/runtimeSettings/agentActivity/activity"),
        Some(&json!("idle"))
    );
    let db = open_gxserver_database(&dead.state.paths).unwrap();
    let dead_marks = crate::session_chat_agent_restarts::read_agent_restarted_at(
        &db,
        &dead.project,
        &dead.session,
    )
    .unwrap();
    assert_eq!(dead_marks.len(), 1);

    // Dead background-only session: settled idle WITHOUT a false interrupted-turn mark.
    let bg_marks =
        crate::session_chat_agent_restarts::read_agent_restarted_at(&db, &dead.project, &bg_sid)
            .unwrap();
    assert!(bg_marks.is_empty());

    // A Stop the user pressed before the restart is still known, so messages the dead host held
    // wait for the user; a turn nobody stopped gets no such flag.
    let bg_after = DomainRepository::new(&db, dead.state.metadata.server_id.as_str())
        .get_session(&dead.project, &bg_sid)
        .unwrap()
        .unwrap();
    let stopped = "/runtimeSettings/agentActivity/userInterrupted";
    assert_eq!(bg_after.pointer(stopped), Some(&json!(true)));
    assert_eq!(dead_stored.pointer(stopped), None);

    // Alive session: untouched (still exists, still working, no interrupted mark).
    let repo = DomainRepository::new(&db, dead.state.metadata.server_id.as_str());
    let alive_after = repo
        .get_session(&dead.project, &alive_sid)
        .unwrap()
        .unwrap();
    assert_eq!(
        alive_after.pointer("/providerState/lifecycleState"),
        Some(&json!("exists"))
    );
    assert_eq!(
        alive_after.pointer("/runtimeSettings/agentActivity/activity"),
        Some(&json!("working"))
    );
    let alive_marks =
        crate::session_chat_agent_restarts::read_agent_restarted_at(&db, &dead.project, &alive_sid)
            .unwrap();
    assert!(alive_marks.is_empty());
    drop(db);

    // End-to-end readSessionChat on the dead mid-turn session: not working, lifecycle interrupted,
    // and agentRestartedAt populated so gx-chat-core renders "Agent was interrupted".
    let routed = route_http(
        dead.state.clone(),
        rpc_request(
            "/api/readSessionChat",
            &dead.state.auth_token,
            json!({ "params": { "projectId": dead.project, "sessionId": dead.session } }),
        ),
        "read-dead-after-restart".to_string(),
    )
    .await;
    let body = response_json(routed.response).await;
    assert_eq!(body["result"]["working"], json!(false), "{body}");
    assert_eq!(
        body["result"]["lifecycle"]["state"],
        json!("interrupted"),
        "{body}"
    );
    assert_eq!(
        body["result"]["agentRestartedAt"].as_array().map(Vec::len),
        Some(1),
        "{body}"
    );
}

#[test]
fn sleeping_finished_turn_settles_without_false_mark_and_preserves_old_times() {
    let chat = Chat::new("claude", json!({}));
    let db = open_gxserver_database(&chat.state.paths).unwrap();
    let repo = DomainRepository::new(&db, chat.state.metadata.server_id.as_str());

    let old_iso = "2026-12-01T10:00:00.000Z";
    let old_meaningful = "2026-12-01T09:59:00.000Z";
    let old_ms = chrono::DateTime::parse_from_rfc3339(old_iso)
        .unwrap()
        .timestamp_millis();

    // 1. Old sleeping chat whose turn ACTUALLY FINISHED weeks ago (missed Stop hook).
    let finished_tr = chat.state.paths.home_dir.join("finished-old.jsonl");
    std::fs::write(
        &finished_tr,
        format!(
            "{}\n{}\n",
            json!({"type":"user","timestamp":old_iso,"message":{"role":"user","content":"old q"}}),
            json!({"type":"assistant","timestamp":old_iso,"message":{"role":"assistant","content":[{"type":"text","text":"done weeks ago"}]}}),
        ),
    )
    .unwrap();

    // 2. Old already-missing chat (e.g. stuck since 15.0.x) whose transcript turn is STILL OPEN.
    let open_tr = chat.state.paths.home_dir.join("open-old.jsonl");
    std::fs::write(
        &open_tr,
        format!(
            "{}\n{}\n{}\n",
            json!({"type":"user","timestamp":old_iso,"message":{"role":"user","content":"first"}}),
            json!({"type":"assistant","timestamp":old_iso,"message":{"role":"assistant","content":[{"type":"text","text":"ok"}]}}),
            json!({"type":"user","timestamp":old_iso,"message":{"role":"user","content":"still running"}}),
        ),
    )
    .unwrap();

    let stuck_row = repo
        .create_session(
            &serde_json::from_value(json!({
                "projectId": chat.project,
                "kind": "agent",
                "agentId": "claude",
                "title": "StuckFrom15_0_x",
                "lifecycleState": "running",
            }))
            .unwrap(),
            false,
        )
        .unwrap();
    let stuck_sid = stuck_row["sessionId"].as_str().unwrap().to_string();

    let old_activity = json!({
        "activity": "working",
        "workingSource": "explicit",
        "workingStartedAt": old_iso,
        "lastChangedAt": old_iso,
        "lastMeaningfulActivityAt": old_meaningful
    });
    for (sid, lifecycle, tr) in [
        (&chat.session, "sleeping", &finished_tr),
        (&stuck_sid, "running", &open_tr),
    ] {
        let mut upd = serde_json::Map::new();
        upd.insert("projectId".into(), json!(chat.project));
        upd.insert("sessionId".into(), json!(sid));
        upd.insert("lifecycleState".into(), json!(lifecycle));
        upd.insert(
            "providerState".into(),
            json!({"provider": "zmx", "lifecycleState": "missing"}),
        );
        upd.insert(
            "runtimeSettings".into(),
            json!({
                "sessionPersistenceProvider": "zmx",
                "nonCliMode": true,
                "acpMode": true,
                "acpFamily": "claude",
                "agentName": "claude",
                "agentSessionPath": tr.to_string_lossy(),
                "agentActivity": old_activity,
                "keepOtherSetting": "preserved"
            }),
        );
        repo.update_session_for_lifecycle(&upd).unwrap();
    }
    drop(db);

    let live = HashSet::new();
    let cycled = HashSet::new();
    let settled = crate::server::session_state_sync::settle_interrupted_dead_sessions_at_startup(
        &chat.state.paths,
        chat.state.metadata.server_id.as_str(),
        Some(&live),
        &cycled,
    );
    assert_eq!(settled, 2);

    let db = open_gxserver_database(&chat.state.paths).unwrap();
    let repo = DomainRepository::new(&db, chat.state.metadata.server_id.as_str());

    // Finished sleeping chat: idle, old times preserved, unrelated runtimeSettings kept, NO mark.
    let finished_after = repo
        .get_session(&chat.project, &chat.session)
        .unwrap()
        .unwrap();
    assert_eq!(
        finished_after.pointer("/runtimeSettings/agentActivity/activity"),
        Some(&json!("idle"))
    );
    assert_eq!(
        finished_after.pointer("/runtimeSettings/agentActivity/lastChangedAt"),
        Some(&json!(old_iso))
    );
    assert_eq!(
        finished_after.pointer("/runtimeSettings/agentActivity/lastMeaningfulActivityAt"),
        Some(&json!(old_meaningful))
    );
    assert_eq!(
        finished_after.pointer("/runtimeSettings/keepOtherSetting"),
        Some(&json!("preserved"))
    );
    let finished_marks = crate::session_chat_agent_restarts::read_agent_restarted_at(
        &db,
        &chat.project,
        &chat.session,
    )
    .unwrap();
    assert!(
        finished_marks.is_empty(),
        "a finished sleeping chat must not get a false interrupted mark"
    );

    // Stuck open-turn chat from 15.0.x: idle, old times preserved, AND marked at its OLD time (not now).
    let stuck_after = repo
        .get_session(&chat.project, &stuck_sid)
        .unwrap()
        .unwrap();
    assert_eq!(
        stuck_after.pointer("/runtimeSettings/agentActivity/activity"),
        Some(&json!("idle"))
    );
    assert_eq!(
        stuck_after.pointer("/runtimeSettings/agentActivity/lastChangedAt"),
        Some(&json!(old_iso))
    );
    let stuck_marks =
        crate::session_chat_agent_restarts::read_agent_restarted_at(&db, &chat.project, &stuck_sid)
            .unwrap();
    assert_eq!(stuck_marks, vec![old_ms]);
}

#[test]
fn wire_cycled_working_session_is_settled_and_marked_interrupted() {
    let chat = Chat::new("claude", json!({}));
    let db = open_gxserver_database(&chat.state.paths).unwrap();
    let repo = DomainRepository::new(&db, chat.state.metadata.server_id.as_str());

    let ts_iso = "2026-12-01T10:00:00.000Z";
    let before_ms = chrono::Utc::now().timestamp_millis();
    // Simulate what `cycle_wire_incompatible_zmx_session_daemons` already wrote before startup
    // settlement: lifecycleState="sleeping", providerState="missing", while agentActivity is still
    // "working".
    let mut upd = serde_json::Map::new();
    upd.insert("projectId".into(), json!(chat.project));
    upd.insert("sessionId".into(), json!(chat.session));
    upd.insert("lifecycleState".into(), json!("sleeping"));
    upd.insert(
        "providerState".into(),
        json!({"provider": "zmx", "lifecycleState": "missing"}),
    );
    upd.insert(
        "runtimeSettings".into(),
        json!({
            "sessionPersistenceProvider": "zmx",
            "nonCliMode": true,
            "acpMode": true,
            "acpFamily": "claude",
            "agentName": "claude",
            "agentActivity": {
                "activity": "working",
                "workingSource": "explicit",
                "workingStartedAt": ts_iso,
                "lastChangedAt": ts_iso
            }
        }),
    );
    repo.update_session_for_lifecycle(&upd).unwrap();
    drop(db);

    let live = HashSet::new();
    let cycled: HashSet<(String, String)> = [(chat.project.clone(), chat.session.clone())]
        .into_iter()
        .collect();
    let settled = crate::server::session_state_sync::settle_interrupted_dead_sessions_at_startup(
        &chat.state.paths,
        chat.state.metadata.server_id.as_str(),
        Some(&live),
        &cycled,
    );
    assert_eq!(settled, 1);

    let stored = chat.stored();
    assert_eq!(
        stored.pointer("/runtimeSettings/agentActivity/activity"),
        Some(&json!("idle"))
    );
    let db = open_gxserver_database(&chat.state.paths).unwrap();
    let marks = crate::session_chat_agent_restarts::read_agent_restarted_at(
        &db,
        &chat.project,
        &chat.session,
    )
    .unwrap();
    assert_eq!(marks.len(), 1);
    // Freshly cycled sessions are marked at current startup time, not the stale turn start.
    assert!(marks[0] >= before_ms);
}
