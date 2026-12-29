use super::*;

#[test]
fn three_command_script_handles_completion_before_and_after_output_with_right_title() {
    let script = r#"const rs = await Promise.all([
  tools.exec_command({cmd:"env TMPDIR=/tmp true",yield_time_ms:1000}),
  tools.exec_command({cmd:"sleep 3",yield_time_ms:1000}),
  tools.exec_command({cmd:"sleep 7",yield_time_ms:15000})]);
for (const r of rs) text(JSON.stringify(r));"#;
    let call = json!({
        "type": "response_item",
        "timestamp": "2026-12-29T10:00:00.000Z",
        "payload": {
            "type": "custom_tool_call",
            "name": "exec",
            "call_id": "call_3cmd",
            "input": script,
        }
    });
    let end_sleep3 = json!({
        "type": "event_msg",
        "timestamp": "2026-12-29T10:00:03.000Z",
        "payload": {
            "type": "item_completed",
            "completed_at_ms": 1_798_538_403_000i64,
            "item": {
                "type": "CommandExecution",
                "process_id": "2002",
                "command": ["/bin/zsh", "-lc", "sleep 3"],
                "status": "completed",
                "exit_code": 0
            }
        }
    });
    let output = json!({
        "type": "response_item",
        "timestamp": "2026-12-29T10:00:07.000Z",
        "payload": {
            "type": "custom_tool_call_output",
            "call_id": "call_3cmd",
            "output": [
                {"type": "input_text", "text": "Script completed\nWall time 7.0 seconds\nOutput:\n"},
                {"type": "input_text", "text": "{\"chunk_id\":\"a\",\"exit_code\":0,\"output\":\"\"}"},
                {"type": "input_text", "text": "{\"chunk_id\":\"b\",\"session_id\":2002,\"output\":\"\"}"},
                {"type": "input_text", "text": "{\"chunk_id\":\"c\",\"exit_code\":0,\"output\":\"\"}"}
            ]
        }
    });

    // Order A: sleep 3 completes BEFORE the exec script output arrives.
    let mut early = RolloutFacts::default();
    early.observe(call.to_string().as_bytes());
    early.observe(end_sleep3.to_string().as_bytes());
    early.observe(output.to_string().as_bytes());
    assert!(
        !early.has_running_background(),
        "finished command must not stick in running when end arrives before output"
    );
    assert_eq!(early.finished.len(), 1);
    assert_eq!(early.finished[0].id, "2002");
    assert_eq!(early.finished[0].title, "sleep 3");
    assert_eq!(early.finished[0].status.as_deref(), Some("completed"));

    // Order B: exec script output arrives BEFORE sleep 3 completes.
    let mut normal = RolloutFacts::default();
    normal.observe(call.to_string().as_bytes());
    normal.observe(output.to_string().as_bytes());
    assert!(normal.has_running_background());
    assert_eq!(normal.running.len(), 1);
    assert_eq!(normal.running[0].id, "2002");
    assert_eq!(normal.running[0].title, "sleep 3");
    normal.observe(end_sleep3.to_string().as_bytes());
    assert!(!normal.has_running_background());
    assert_eq!(normal.finished.len(), 1);
    assert_eq!(normal.finished[0].title, "sleep 3");
}

#[test]
fn bare_session_id_rejects_non_numeric_and_string_literal_mentions() {
    // 1. Bare numeric `text(r.session_id)` is recognized when script reads `.session_id`.
    let mut bare = RolloutFacts::default();
    bare.observe(
        json!({
            "type": "response_item",
            "timestamp": "2026-12-29T10:00:00.000Z",
            "payload": {
                "type": "custom_tool_call",
                "name": "exec",
                "call_id": "call_bare",
                "input": "const r = await tools.exec_command({cmd:\"sleep 150\",yield_time_ms:1000}); text(r.session_id);"
            }
        })
        .to_string()
        .as_bytes(),
    );
    bare.observe(
        json!({
            "type": "response_item",
            "timestamp": "2026-12-29T10:00:01.000Z",
            "payload": {
                "type": "custom_tool_call_output",
                "call_id": "call_bare",
                "output": [
                    {"type": "input_text", "text": "Script completed\nWall time 1.0 seconds\nOutput:\n"},
                    {"type": "input_text", "text": "7788"}
                ]
            }
        })
        .to_string()
        .as_bytes(),
    );
    assert!(bare.has_running_background());
    assert_eq!(bare.running[0].id, "7788");
    assert_eq!(bare.running[0].title, "sleep 150");

    // 2. Template expression `${r.session_id}` is recognized.
    assert!(script_reads_session_id(
        "const r = await tools.exec_command({cmd:\"sleep 60\"}); text(`${r.session_id}`);"
    ));

    // 3. `session_id` inside a shell/SQL string literal must NOT enable bare-number matching.
    let sql_script = "const r = await tools.exec_command({cmd:\"sqlite3 db 'select count(*) from t where session_id=1'\"}); text(42);";
    assert!(!script_reads_session_id(sql_script));
    let mut sql = RolloutFacts::default();
    sql.observe(
        json!({
            "type": "response_item",
            "timestamp": "2026-12-29T10:00:00.000Z",
            "payload": {
                "type": "custom_tool_call",
                "name": "exec",
                "call_id": "call_sql",
                "input": sql_script
            }
        })
        .to_string()
        .as_bytes(),
    );
    sql.observe(
        json!({
            "type": "response_item",
            "timestamp": "2026-12-29T10:00:01.000Z",
            "payload": {
                "type": "custom_tool_call_output",
                "call_id": "call_sql",
                "output": [{"type": "input_text", "text": "42"}]
            }
        })
        .to_string()
        .as_bytes(),
    );
    assert!(!sql.has_running_background());

    // 4. Non-numeric JSON `"session_id": "019a-..."` (e.g. an app/UUID id) is NOT a terminal id.
    let mut non_numeric = RolloutFacts::default();
    non_numeric.observe(
        json!({
            "type": "response_item",
            "timestamp": "2026-12-29T10:00:00.000Z",
            "payload": {
                "type": "custom_tool_call",
                "name": "exec",
                "call_id": "call_uuid",
                "input": "const r = await tools.exec_command({cmd:\"cat meta.json\"}); text(r.output);"
            }
        })
        .to_string()
        .as_bytes(),
    );
    non_numeric.observe(
        json!({
            "type": "response_item",
            "timestamp": "2026-12-29T10:00:01.000Z",
            "payload": {
                "type": "custom_tool_call_output",
                "call_id": "call_uuid",
                "output": [{"type": "input_text", "text": "{\"session_id\":\"019a-bcde\"}"}]
            }
        })
        .to_string()
        .as_bytes(),
    );
    assert!(!non_numeric.has_running_background());
}

#[test]
fn world_state_command_sessions_applies_full_snapshots_and_rfc7386_merge_patches() {
    let mut facts = RolloutFacts::default();

    // Initial full snapshot with A (101) running.
    facts.observe(
        json!({
            "type": "world_state",
            "timestamp": "2026-12-29T10:00:01.000Z",
            "payload": {
                "full": true,
                "state": {
                    "command_sessions": {
                        "sessions": {
                            "101": {"session_id": 101, "status": "Running", "in_use": false}
                        },
                        "omitted": 0,
                        "polling_unavailable": false
                    }
                }
            }
        })
        .to_string()
        .as_bytes(),
    );
    assert_eq!(
        facts
            .running
            .iter()
            .map(|r| r.id.as_str())
            .collect::<Vec<_>>(),
        vec!["101"]
    );

    // Patch 1 (full: false): B (102) starts — A must stay running!
    facts.observe(
        json!({
            "type": "world_state",
            "timestamp": "2026-12-29T10:00:02.000Z",
            "payload": {
                "full": false,
                "state": {
                    "command_sessions": {
                        "sessions": {
                            "102": {"session_id": 102, "status": "Running", "in_use": false}
                        }
                    }
                }
            }
        })
        .to_string()
        .as_bytes(),
    );
    let mut ids: Vec<&str> = facts.running.iter().map(|r| r.id.as_str()).collect();
    ids.sort();
    assert_eq!(ids, vec!["101", "102"]);

    // Patch 2 (full: false): B exits — A must stay running, B moves to finished!
    facts.observe(
        json!({
            "type": "world_state",
            "timestamp": "2026-12-29T10:00:03.000Z",
            "payload": {
                "full": false,
                "state": {
                    "command_sessions": {
                        "sessions": {
                            "102": {"status": "Exited"}
                        }
                    }
                }
            }
        })
        .to_string()
        .as_bytes(),
    );
    assert_eq!(
        facts
            .running
            .iter()
            .map(|r| r.id.as_str())
            .collect::<Vec<_>>(),
        vec!["101"]
    );
    assert_eq!(facts.finished[0].id, "102");
    assert_eq!(facts.finished[0].status, None);

    // Patch 3 (full: false): only A's `in_use` changes — A must stay running!
    facts.observe(
        json!({
            "type": "world_state",
            "timestamp": "2026-12-29T10:00:04.000Z",
            "payload": {
                "full": false,
                "state": {
                    "command_sessions": {
                        "sessions": {
                            "101": {"in_use": true}
                        }
                    }
                }
            }
        })
        .to_string()
        .as_bytes(),
    );
    assert_eq!(
        facts
            .running
            .iter()
            .map(|r| r.id.as_str())
            .collect::<Vec<_>>(),
        vec!["101"]
    );

    // Patch 4 (full: false): null removes A from sessions — A ends!
    facts.observe(
        json!({
            "type": "world_state",
            "timestamp": "2026-12-29T10:00:05.000Z",
            "payload": {
                "full": false,
                "state": {
                    "command_sessions": {
                        "sessions": {
                            "101": null
                        }
                    }
                }
            }
        })
        .to_string()
        .as_bytes(),
    );
    assert!(!facts.has_running_background());
    assert_eq!(facts.finished[0].id, "101");
}

#[test]
fn world_state_preserves_baseline_across_resume_and_guesses_title_only_when_unique() {
    let mut facts = RolloutFacts::default();
    facts.observe(
        json!({
            "type": "world_state",
            "timestamp": "2026-12-29T10:00:01.000Z",
            "payload": {
                "full": true,
                "state": {
                    "command_sessions": {
                        "sessions": {
                            "201": {"session_id": 201, "status": "Running", "in_use": false}
                        },
                        "omitted": 0
                    }
                }
            }
        })
        .to_string()
        .as_bytes(),
    );
    assert_eq!(facts.running.len(), 1);

    // Resume clears `running` while keeping the `command_sessions` baseline for subsequent patches.
    facts.observe(
        json!({
            "type": "session_meta",
            "timestamp": "2026-12-29T10:05:00.000Z",
            "payload": {"id": "019b-test"}
        })
        .to_string()
        .as_bytes(),
    );
    assert!(!facts.has_running_background());

    // Two unmatched commands in one exec call -> do NOT guess a potentially wrong title.
    facts.observe(
        json!({
            "type": "response_item",
            "timestamp": "2026-12-29T10:05:01.000Z",
            "payload": {
                "type": "custom_tool_call",
                "name": "exec",
                "call_id": "call_ambig",
                "input": "await tools.exec_command({cmd:\"sleep 10\"}); await tools.exec_command({cmd:\"sleep 20\"}); text(\"ok\");"
            }
        })
        .to_string()
        .as_bytes(),
    );
    facts.observe(
        json!({
            "type": "response_item",
            "timestamp": "2026-12-29T10:05:02.000Z",
            "payload": {
                "type": "custom_tool_call_output",
                "call_id": "call_ambig",
                "output": [{"type": "input_text", "text": "ok"}]
            }
        })
        .to_string()
        .as_bytes(),
    );
    // Post-resume merge patch removes old 201 and adds new 202.
    facts.observe(
        json!({
            "type": "world_state",
            "timestamp": "2026-12-29T10:05:03.000Z",
            "payload": {
                "full": false,
                "state": {
                    "command_sessions": {
                        "sessions": {
                            "201": null,
                            "202": {"session_id": 202, "status": "Running", "in_use": false}
                        }
                    }
                }
            }
        })
        .to_string()
        .as_bytes(),
    );
    assert_eq!(facts.running.len(), 1);
    assert_eq!(facts.running[0].id, "202");
    assert_eq!(
        facts.running[0].title, "",
        "ambiguous unmatched exec commands must leave title empty rather than guess"
    );

    // Early completion from an aborted turn does not poison a reused session id in a later turn.
    facts.observe(
        json!({
            "type": "response_item",
            "timestamp": "2026-12-29T10:06:00.000Z",
            "payload": {
                "type": "custom_tool_call",
                "name": "exec",
                "call_id": "call_aborted",
                "input": "await tools.exec_command({cmd:\"sleep 3\"});"
            }
        })
        .to_string()
        .as_bytes(),
    );
    facts.observe(
        json!({
            "type": "event_msg",
            "timestamp": "2026-12-29T10:06:01.000Z",
            "payload": {
                "type": "item_completed",
                "completed_at_ms": 1_798_538_761_000i64,
                "item": {"type": "CommandExecution", "process_id": "300", "status": "completed", "exit_code": 0}
            }
        })
        .to_string()
        .as_bytes(),
    );
    facts.observe(
        json!({
            "type": "event_msg",
            "timestamp": "2026-12-29T10:06:02.000Z",
            "payload": {"type": "turn_aborted"}
        })
        .to_string()
        .as_bytes(),
    );
    assert!(facts.early_completed.is_empty());
}
