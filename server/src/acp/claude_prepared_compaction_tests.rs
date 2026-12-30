use std::fs;

use serde_json::{json, Value};

use super::super::claude_in_place_compaction::summary_text;
use super::super::claude_prepared_compaction_stream::{
    holds_only_the_copy_file, inspect_compacted_copy_file, plan_copy_file, write_copy_from_plan,
    CopyScope,
};
use super::*;

fn write_rows(path: &std::path::Path, rows: &[Value]) -> String {
    let text: String = rows.iter().map(|row| format!("{row}\n")).collect();
    fs::write(path, &text).unwrap();
    text
}

fn call_row(uuid: &str, parent: Option<&str>, msg_id: &str, tool_id: &str, session: &str) -> Value {
    json!({
        "type": "assistant",
        "uuid": uuid,
        "parentUuid": parent,
        "sessionId": session,
        "message": {
            "id": msg_id,
            "role": "assistant",
            "stop_reason": "tool_use",
            "content": [{ "type": "tool_use", "id": tool_id, "name": "Read", "input": { "path": "a.png" } }],
        }
    })
}

fn result_row(
    uuid: &str,
    parent: &str,
    tool_id: &str,
    session: &str,
    payload: &str,
    bg_task: Option<&str>,
) -> Value {
    let mut row = json!({
        "type": "user",
        "uuid": uuid,
        "parentUuid": parent,
        "sessionId": session,
        "message": {
            "role": "user",
            "content": [{
                "type": "tool_result",
                "tool_use_id": tool_id,
                "content": [{ "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": payload } }],
            }],
        }
    });
    if let Some(bg) = bg_task {
        row["toolUseResult"] = json!({ "backgroundTaskId": bg, "other": 1 });
    }
    row
}

fn assistant_end(uuid: &str, parent: &str, msg_id: &str, text: &str, session: &str) -> Value {
    json!({
        "type": "assistant",
        "uuid": uuid,
        "parentUuid": parent,
        "sessionId": session,
        "message": {
            "id": msg_id,
            "role": "assistant",
            "stop_reason": "end_turn",
            "content": [{ "type": "text", "text": text }],
        }
    })
}

#[test]
fn streaming_full_copy_matches_legacy_copy_rows_and_handles_parallel_calls_and_live_tail() {
    let root = tempfile::tempdir().unwrap();
    let src = root.path().join("src.jsonl");
    let dst = root.path().join("copy.jsonl");
    let rows = vec![
        json!({ "type": "user", "uuid": "u1", "parentUuid": null, "sessionId": "src-1", "message": { "role": "user", "content": "start" } }),
        json!({ "type": "progress", "uuid": "p1", "parentUuid": "u1", "sessionId": "src-1", "data": { "x": 1 } }),
        call_row("a1", Some("p1"), "m-par", "t1", "src-1"),
        call_row("a2", Some("a1"), "m-par", "t2", "src-1"),
        result_row("r1", "a2", "t1", "src-1", "IMG1", Some("bg-1")),
        result_row("r2", "r1", "t2", "src-1", "IMG2", None),
        assistant_end("a3", "r2", "m-end", "done", "src-1"),
        // An in-flight tool call after the cut that must not become the cut.
        call_row("a4", Some("a3"), "m-open", "t3", "src-1"),
    ];
    let mut text = write_rows(&src, &rows);
    // Simulate a truncated final line still being written by Claude.
    text.push_str("{\"type\":\"progress\",\"uuid\":\"half");
    fs::write(&src, &text).unwrap();

    let legacy_cut = cut_point(&text).expect("legacy finds cut");
    assert_eq!(legacy_cut, "a3");
    let plan = plan_copy_file(&src, CopyScope::Full).expect("stream finds cut");
    assert_eq!(plan.cut, legacy_cut);
    assert!(!plan.shortened);

    write_copy_from_plan(&src, &dst, &plan, "copy-1").unwrap();
    let streamed_text = fs::read_to_string(&dst).unwrap();
    let legacy_text = copy_rows(&text, &legacy_cut, "copy-1").unwrap();

    let streamed_entries = parse_transcript(&streamed_text, false).unwrap();
    let legacy_entries = parse_transcript(&legacy_text, false).unwrap();
    assert_eq!(streamed_entries, legacy_entries);
}

/// A job in the middle of its second step, whose first step made two calls. `parents` are the
/// calls' and results' parents: Claude writes both orders.
fn several_calls(parents: [&str; 3]) -> Vec<Value> {
    let [a2, r1, r2] = parents;
    vec![
        json!({ "type": "user", "uuid": "u1", "parentUuid": null, "sessionId": "src-1", "message": { "role": "user", "content": "start" } }),
        call_row("a1", Some("u1"), "m-1", "t1", "src-1"),
        call_row("a2", Some(a2), "m-1", "t2", "src-1"),
        result_row("r1", r1, "t1", "src-1", "ONE", None),
        result_row("r2", r2, "t2", "src-1", "TWO", None),
        call_row("a3", Some("r2"), "m-2", "t3", "src-1"),
    ]
}

#[test]
fn a_job_whose_steps_make_several_calls_has_a_place_to_cut() {
    let root = tempfile::tempdir().unwrap();
    let src = root.path().join("src.jsonl");
    let dst = root.path().join("copy.jsonl");
    // One after another, and side by side.
    for parents in [["a1", "a2", "r1"], ["a1", "a1", "a2"]] {
        let rows = several_calls(parents);
        let text = write_rows(&src, &rows);
        assert_eq!(cut_point(&text).as_deref(), Some("r2"), "{parents:?}");
        let plan = plan_copy_file(&src, CopyScope::Full).expect("stream finds cut");
        assert_eq!(plan.cut, "r2", "{parents:?}");
        write_copy_from_plan(&src, &dst, &plan, "copy-1").unwrap();
        let copy = fs::read_to_string(&dst).unwrap();
        assert!(copy.contains("ONE") && copy.contains("TWO"), "{parents:?}");

        // Until the next message is there, more calls of this one can still follow.
        let text = write_rows(&src, &rows[..5]);
        assert_eq!(cut_point(&text), None, "{parents:?}");
        assert!(plan_copy_file(&src, CopyScope::Full).is_none());
        let mut open = rows[..5].to_vec();
        open.push(call_row("a2b", Some("r2"), "m-1", "t2b", "src-1"));
        let text = write_rows(&src, &open);
        assert_eq!(cut_point(&text), None, "{parents:?}");
        assert!(plan_copy_file(&src, CopyScope::Full).is_none());
    }
}

/// A message whose second call never got its result (stopped, or the program ended) is not whole
/// after its first one: a cut there would leave half of it in the summary and half behind it.
#[test]
fn a_message_with_an_unanswered_later_call_is_never_cut_in_two() {
    let root = tempfile::tempdir().unwrap();
    let src = root.path().join("src.jsonl");
    // The later call follows the first one's result, or stands beside it, off the active chain.
    for (a2, a3) in [("r1", "a2"), ("a1", "r1")] {
        let mut rows = vec![
            json!({ "type": "user", "uuid": "u1", "parentUuid": null, "sessionId": "src-1", "message": { "role": "user", "content": "start" } }),
            call_row("a0", Some("u1"), "m-0", "t0", "src-1"),
            result_row("r0", "a0", "t0", "src-1", "ZERO", None),
            call_row("a1", Some("r0"), "m-1", "t1", "src-1"),
            result_row("r1", "a1", "t1", "src-1", "ONE", None),
            call_row("a2", Some(a2), "m-1", "t2", "src-1"),
            call_row("a3", Some(a3), "m-2", "t3", "src-1"),
            result_row("r3", "a3", "t3", "src-1", "THREE", None),
            call_row("a4", Some("r3"), "m-3", "t4", "src-1"),
        ];
        for upto in [7, 8, 9] {
            let text = write_rows(&src, &rows[..upto]);
            let case = format!("{a2} {a3} {upto}");
            assert_eq!(cut_point(&text).as_deref(), Some("r0"), "{case}");
            let plan = plan_copy_file(&src, CopyScope::Full).expect("the step before is whole");
            assert_eq!(plan.cut, "r0", "{case}");
        }
        // Answered after all: the message is whole, and so is what came after it.
        rows.insert(6, result_row("r2", "a2", "t2", "src-1", "TWO", None));
        if a3 == "a2" {
            rows[7] = call_row("a3", Some("r2"), "m-2", "t3", "src-1");
        }
        let text = write_rows(&src, &rows);
        assert_eq!(cut_point(&text).as_deref(), Some("r3"), "{a2} {a3}");
        let plan = plan_copy_file(&src, CopyScope::Full).expect("whole");
        assert_eq!(plan.cut, "r3", "{a2} {a3}");
    }
}

#[test]
fn from_last_compaction_omits_pre_compaction_history_and_remaps_copy_of_parents() {
    let root = tempfile::tempdir().unwrap();
    let src = root.path().join("multi.jsonl");
    let dst_short = root.path().join("copy-short.jsonl");
    let dst_full = root.path().join("copy-full.jsonl");
    let big_img = "A".repeat(128 * 1024);

    let mut kept_call = call_row("s2-c1-copy", Some("b2-sum"), "m-kept-2", "t-kept", "src-2");
    kept_call["copyOf"] = json!("s2-c1");
    // Claude names the original pre-compaction call as parentUuid of the copied result!
    let mut kept_res = result_row("s2-r1-copy", "s2-c1", "t-kept", "src-2", "small", None);
    kept_res["copyOf"] = json!("s2-r1");

    let rows = vec![
        // Segment 1 (huge pre-compaction images)
        json!({ "type": "user", "uuid": "u0", "parentUuid": null, "sessionId": "src-2", "message": { "content": "hi" } }),
        call_row("s1-c0", Some("u0"), "m-s1-0", "t-s1-0", "src-2"),
        result_row("s1-r0", "s1-c0", "t-s1-0", "src-2", &big_img, None),
        // Compaction 1
        json!({ "type": "system", "subtype": "compact_boundary", "uuid": "b1", "parentUuid": null, "logicalParentUuid": "s1-r0", "sessionId": "src-2" }),
        json!({ "type": "user", "uuid": "b1-sum", "parentUuid": "b1", "sessionId": "src-2", "isCompactSummary": true, "message": { "content": "This session is being continued from a previous conversation. Seg 1." } }),
        // Segment 2 (more huge pre-compaction images + kept call/result)
        call_row("s2-c0", Some("b1-sum"), "m-s2-0", "t-s2-0", "src-2"),
        result_row("s2-r0", "s2-c0", "t-s2-0", "src-2", &big_img, None),
        call_row("s2-c1", Some("s2-r0"), "m-s2-1", "t-kept", "src-2"),
        result_row("s2-r1", "s2-c1", "t-kept", "src-2", "small", None),
        // Compaction 2 (in-place hook compaction with copyOf rows)
        json!({ "type": "system", "subtype": "compact_boundary", "uuid": "b2", "parentUuid": null, "logicalParentUuid": "s2-r1", "sessionId": "src-2" }),
        json!({ "type": "user", "uuid": "b2-sum", "parentUuid": "b2", "sessionId": "src-2", "rowSource": "hook", "message": { "content": "This session is being continued from a previous conversation. Seg 2." } }),
        kept_call,
        kept_res,
        // Active Segment 3
        json!({ "type": "user", "uuid": "s3-u1", "parentUuid": "s2-r1-copy", "sessionId": "src-2", "message": { "content": "finish up" } }),
        assistant_end("s3-a1", "s3-u1", "m-s3-1", "all done", "src-2"),
    ];
    write_rows(&src, &rows);
    let src_bytes = fs::metadata(&src).unwrap().len();

    let short_plan = plan_copy_file(&src, CopyScope::FromLastCompaction).unwrap();
    assert!(short_plan.shortened);
    assert_eq!(short_plan.cut, "s3-a1");
    assert!(
        short_plan.estimated_copy_bytes < src_bytes / 10,
        "short plan estimate ({}) should be far below source ({})",
        short_plan.estimated_copy_bytes,
        src_bytes
    );

    let short_bytes = write_copy_from_plan(&src, &dst_short, &short_plan, "copy-short").unwrap();
    assert!(
        short_bytes < src_bytes / 10,
        "short copy ({short_bytes}) should drop pre-compaction images from {src_bytes}"
    );

    let short_text = fs::read_to_string(&dst_short).unwrap();
    let short_entries = parse_transcript(&short_text, false).unwrap();
    assert_eq!(uuid_of(&short_entries[0]), Some("b2"));
    assert!(
        short_entries[0].get("logicalParentUuid").is_none(),
        "logicalParentUuid to omitted history is stripped on the starting boundary"
    );
    let copied_res = short_entries
        .iter()
        .find(|row| uuid_of(row) == Some("s2-r1-copy"))
        .unwrap();
    assert_eq!(
        str_field(copied_res, "parentUuid"),
        Some("s2-c1-copy"),
        "copyOf result is reparented onto the kept call copy inside the shortened file"
    );
    // The shortened copy itself has a completely self-contained active chain!
    assert_eq!(cut_point(&short_text).as_deref(), Some("s3-a1"));

    // Full scope keeps every row from u0 so older Claude Code restart adoption loses nothing.
    let full_plan = plan_copy_file(&src, CopyScope::Full).unwrap();
    assert!(!full_plan.shortened);
    let full_bytes = write_copy_from_plan(&src, &dst_full, &full_plan, "copy-full").unwrap();
    assert!(full_bytes > short_bytes * 10);
    let full_entries = parse_transcript(&fs::read_to_string(&dst_full).unwrap(), false).unwrap();
    assert_eq!(uuid_of(&full_entries[0]), Some("u0"));
}

#[test]
fn rewind_before_compaction_keeps_full_copy_instead_of_cutting_at_abandoned_boundary() {
    let root = tempfile::tempdir().unwrap();
    let src = root.path().join("rewound.jsonl");
    let rows = vec![
        json!({ "type": "user", "uuid": "u0", "parentUuid": null, "sessionId": "src-r", "message": { "content": "start" } }),
        assistant_end("a0", "u0", "m0", "first reply", "src-r"),
        // An earlier branch compacted, then the user rewound to a0 and carried on there.
        json!({ "type": "system", "subtype": "compact_boundary", "uuid": "b-old", "parentUuid": null, "sessionId": "src-r" }),
        json!({ "type": "user", "uuid": "b-old-sum", "parentUuid": "b-old", "sessionId": "src-r", "isCompactSummary": true, "message": { "content": "This session is being continued from a previous conversation." } }),
        json!({ "type": "user", "uuid": "u-rewind", "parentUuid": "a0", "sessionId": "src-r", "message": { "content": "try another way" } }),
        assistant_end("a-rewind", "u-rewind", "m1", "new branch reply", "src-r"),
    ];
    write_rows(&src, &rows);

    let plan = plan_copy_file(&src, CopyScope::FromLastCompaction).unwrap();
    assert_eq!(plan.cut, "a-rewind");
    assert!(
        !plan.shortened,
        "active chain starts at u0, not the abandoned compact_boundary b-old"
    );
    assert_eq!(plan.start_entry_index, 0);
}

#[test]
fn streaming_copy_inspection_and_holds_only_the_copy_match_legacy_on_untouched_and_resumed() {
    let root = tempfile::tempdir().unwrap();
    let copy_path = root.path().join("copy.jsonl");
    let rows = vec![
        json!({ "type": "user", "uuid": "u1", "parentUuid": null, "sessionId": "copy-id", "message": { "content": "hi" } }),
        assistant_end("r1", "u1", "m1", "reply", "copy-id"),
        json!({ "type": "custom-title", "customTitle": COPY_TITLE, "sessionId": "copy-id" }),
        json!({ "type": "queue-operation", "operation": "enqueue", "content": "/compact" }),
        json!({ "type": "system", "subtype": "compact_boundary", "uuid": "b", "parentUuid": null, "sessionId": "copy-id" }),
        json!({ "type": "user", "uuid": "s", "parentUuid": "b", "sessionId": "copy-id", "isCompactSummary": true, "message": { "role": "user", "content": "This session is being continued from a previous conversation. Read /p/copy-id.jsonl." } }),
        json!({ "type": "attachment", "uuid": "att", "parentUuid": "s", "sessionId": "copy-id", "attachment": { "type": "file" }, "rendered": [{ "content": "Called Read on notes.txt" }] }),
    ];
    let text = write_rows(&copy_path, &rows);

    let inspected = inspect_compacted_copy_file(&copy_path, "r1", "copy-id", "src-id")
        .expect("valid compacted copy");
    let legacy_summary = summary_text(&text, "r1", "copy-id", "src-id", false);
    assert_eq!(inspected, legacy_summary);
    assert!(holds_only_the_copy_file(&copy_path, "r1"));
    assert!(holds_only_the_copy(&text, "r1"));

    // Mid-line truncated write during an interrupted /compact is still safe to delete.
    let truncated = format!("{text}{{\"type\":\"progress\",\"uuid\":\"half");
    fs::write(&copy_path, &truncated).unwrap();
    assert!(holds_only_the_copy_file(&copy_path, "r1"));
    assert!(holds_only_the_copy(&truncated, "r1"));
    assert!(inspect_compacted_copy_file(&copy_path, "r1", "copy-id", "src-id").is_none());

    // A copy a user resumed (queued prompt or user turn) is never valid or deleted.
    let resumed = format!(
        "{text}{}\n",
        json!({ "type": "user", "uuid": "u-user", "message": { "role": "user", "content": "continue here" } })
    );
    fs::write(&copy_path, &resumed).unwrap();
    assert!(inspect_compacted_copy_file(&copy_path, "r1", "copy-id", "src-id").is_none());
    assert!(!holds_only_the_copy_file(&copy_path, "r1"));
    assert!(!holds_only_the_copy(&resumed, "r1"));
}

#[test]
fn compact_boundary_with_preserved_segment_or_messages_keeps_full_copy() {
    let root = tempfile::tempdir().unwrap();
    let make = |name: &str, compact_metadata: Value| {
        let path = root.path().join(name);
        let rows = vec![
            json!({ "type": "user", "uuid": "u0", "parentUuid": null, "sessionId": "src-p", "message": { "content": "kept before boundary" } }),
            assistant_end("a0", "u0", "m0", "reply before boundary", "src-p"),
            json!({
                "type": "system",
                "subtype": "compact_boundary",
                "uuid": "b1",
                "parentUuid": null,
                "logicalParentUuid": "a0",
                "sessionId": "src-p",
                "compactMetadata": compact_metadata,
            }),
            json!({ "type": "user", "uuid": "b1-sum", "parentUuid": "b1", "sessionId": "src-p", "isCompactSummary": true, "message": { "content": "This session is being continued from a previous conversation." } }),
            json!({ "type": "user", "uuid": "u1", "parentUuid": "b1-sum", "sessionId": "src-p", "message": { "content": "next" } }),
            assistant_end("a1", "u1", "m1", "done", "src-p"),
        ];
        write_rows(&path, &rows);
        path
    };

    let with_segment = make(
        "segment.jsonl",
        json!({ "trigger": "auto", "preservedSegment": { "anchorUuid": "u0", "tailUuid": "a0" } }),
    );
    let seg_plan = plan_copy_file(&with_segment, CopyScope::FromLastCompaction).unwrap();
    assert!(!seg_plan.shortened, "preservedSegment must keep full copy");
    assert_eq!(seg_plan.start_entry_index, 0);

    let with_messages = make(
        "messages.jsonl",
        json!({ "trigger": "auto", "preservedMessages": ["u0", "a0"] }),
    );
    let msg_plan = plan_copy_file(&with_messages, CopyScope::FromLastCompaction).unwrap();
    assert!(!msg_plan.shortened, "preservedMessages must keep full copy");
    assert_eq!(msg_plan.start_entry_index, 0);

    let with_empty = make(
        "empty.jsonl",
        json!({ "trigger": "auto", "preservedSegment": null, "preservedMessages": [] }),
    );
    let empty_plan = plan_copy_file(&with_empty, CopyScope::FromLastCompaction).unwrap();
    assert!(
        empty_plan.shortened,
        "null preservedSegment and empty preservedMessages still allow shortening"
    );
    assert_eq!(empty_plan.start_entry_index, 2);
}
