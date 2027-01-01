use super::*;
use crate::domain::repository::session_identity::SESSIONS_MATCHING_IDENTITY_SQL;
use serde_json::{json, Value};

/// Issue #2587: the lookup must stay on its two indexes (SQLite goes back to reading the whole
/// project without an error when the query and an index expression drift apart) and must find
/// exactly the rows the plain `id OR path` filter it replaced found.
#[test]
fn identity_lookup_uses_its_indexes_and_finds_the_same_rows() {
    let (temp, db) = open_test_database();
    let repository = DomainRepository::new(&db, "S7k");
    let project = |name: &str| {
        let folder = temp.path().join(name);
        std::fs::create_dir(&folder).expect("project folder");
        let project = repository
            .create_project(
                json!({ "name": name, "path": folder })
                    .as_object()
                    .expect("params"),
            )
            .expect("project created");
        value_str(&project, "projectId").to_string()
    };
    let (project_id, other_project_id) = (project("One"), project("Two"));
    let add = |project_id: &str, runtime_settings: Value, updated_at: &str| {
        let session = repository
            .create_session(
                json!({ "projectId": project_id, "title": "Chat" })
                    .as_object()
                    .expect("params"),
                false,
            )
            .expect("session created");
        db.execute(
            "UPDATE sessions SET runtimeSettingsJson = ?2, updatedAt = ?3 WHERE sessionId = ?1",
            [
                value_str(&session, "sessionId"),
                runtime_settings.to_string().as_str(),
                updated_at,
            ],
        )
        .expect("identity stored");
    };
    let rows = [
        json!({ "agentSessionId": "one", "agentSessionPath": "/a.jsonl" }),
        json!({ "agentSessionId": "one", "agentSessionPath": "/b.jsonl" }),
        json!({ "agentSessionId": "two", "agentSessionPath": "/a.jsonl" }),
        json!({ "agentSessionId": "  one " }),
        json!({ "agentSessionPath": " /a.jsonl " }),
        json!({ "agentSessionId": 7, "agentSessionPath": null }),
        json!({ "agentSessionId": "" }),
        json!({}),
    ];
    for (index, row) in rows.iter().enumerate() {
        // Pairs share a time, so the second sort key decides too.
        add(
            &project_id,
            row.clone(),
            &format!("2026-12-0{}T00:00:00.000Z", index / 2 + 1),
        );
    }
    add(
        &other_project_id,
        rows[0].clone(),
        "2026-12-09T00:00:00.000Z",
    );

    let plain = |id: Option<&str>, path: Option<&str>| -> Vec<String> {
        db.prepare(
            "SELECT sessionId FROM sessions WHERE projectId = ?1
               AND (trim(json_extract(runtimeSettingsJson, '$.agentSessionId')) = ?2
                 OR trim(json_extract(runtimeSettingsJson, '$.agentSessionPath')) = ?3)
             ORDER BY updatedAt DESC, sessionId ASC",
        )
        .expect("plain query")
        .query_map(rusqlite::params![project_id, id, path], |row| row.get(0))
        .expect("plain rows")
        .collect::<Result<_, _>>()
        .expect("plain ids")
    };
    let found = |id: Option<&str>, path: Option<&str>| -> Vec<String> {
        repository
            .list_sessions_matching_identity(&project_id, id, path)
            .expect("identity lookup")
            .iter()
            .map(|session| value_str(session, "sessionId").to_string())
            .collect()
    };
    assert_eq!(found(Some("one"), Some("/a.jsonl")).len(), 5);
    for id in [
        None,
        Some("one"),
        Some("two"),
        Some("7"),
        Some(""),
        Some("none"),
    ] {
        for path in [None, Some("/a.jsonl"), Some("/b.jsonl"), Some("/none")] {
            assert_eq!(found(id, path), plain(id, path), "id {id:?}, path {path:?}");
        }
    }

    let plan = db
        .prepare(&format!(
            "EXPLAIN QUERY PLAN {SESSIONS_MATCHING_IDENTITY_SQL}"
        ))
        .expect("plan")
        .query_map(["", "", ""], |row| row.get::<_, String>(3))
        .expect("plan rows")
        .collect::<Result<Vec<_>, _>>()
        .expect("plan text")
        .join("\n");
    for index in [
        "idx_sessions_project_agent_session_id (projectId=? AND <expr>=?)",
        "idx_sessions_project_agent_session_path (projectId=? AND <expr>=?)",
    ] {
        assert!(plan.contains(index), "{index} is not used:\n{plan}");
    }

    // A damaged row is left out; the plain filter failed for its whole project.
    db.execute(
        "INSERT INTO sessions (projectId, sessionId, kind, title, lifecycleState, providerStateJson,
                               zmxName, runtimeSettingsJson, createdAt, updatedAt)
         VALUES (?1, 'Gdamaged', 'agent', 'Damaged', 'stopped', '{}', 'damaged', '{broken',
                 '2026-12-08T00:00:00.000Z', '2026-12-08T00:00:00.000Z')",
        [&project_id],
    )
    .expect("damaged row stored");
    assert_eq!(found(Some("two"), None).len(), 1);
}
