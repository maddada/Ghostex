use rquickjs::{Context, Promise, Runtime};

use super::*;

/// Runs the plugin's `session.compact` hook the way Claude Code does, on a chat whose newest
/// messages are `messages`, and says what came back: `None` when it left the compaction to
/// Claude (`next(e)`), else each message handed back (its handle, or `summary`).
fn compact(ready: Option<Value>, event: Value) -> Option<Vec<String>> {
    let source = include_str!("claude_quick_compact_plugin/register.js")
        .replace("export const register", "globalThis.register");
    let files = match ready {
        Some(ready) => json!({ "/hand/ready.json": ready.to_string() }),
        None => json!({}),
    };
    let script = format!(
        r#"
        const files = {files};
        const hooks = {{}};
        register((name, hook) => {{ hooks[name] = hook }});
        const $ = {{
            env: {{ get: async name => name === 'GHOSTEX_QUICK_COMPACT_DIR' ? '/hand' : undefined }},
            session: {{ id: async () => 'chat' }},
            fs: {{
                exists: async path => path in files,
                read: async path => files[path],
                write: async (path, text) => {{ files[path] = text }},
            }},
        }};
        hooks['session.compact']($, {event}, async () => 'usual').then(
            result => result === 'usual'
                ? 'usual'
                : JSON.stringify(result.messages.map(m => m.handle ?? (m.text === 'the summary' ? 'summary' : '?'))),
            error => 'failed: ' + error,
        );
        "#
    );
    let runtime = Runtime::new().unwrap();
    let context = Context::full(&runtime).unwrap();
    let answer: String = context.with(|ctx| {
        ctx.eval::<(), _>(source).unwrap();
        ctx.eval::<Promise, _>(script).unwrap().finish().unwrap()
    });
    (answer != "usual").then(|| serde_json::from_str(&answer).expect(&answer))
}

fn ready(cut: &str) -> Value {
    json!({ "session": "chat", "cut": cut, "summary": "the summary", "summaryTokens": 1_000, "limit": 10_000 })
}

fn call(handle: &str, id: &str) -> Value {
    json!({ "handle": handle, "role": "assistant", "text": "", "toolUses": [{ "tool_use_id": id, "tool": "Bash", "input": { "command": "x" } }] })
}

fn result(handle: &str, id: &str) -> Value {
    json!({ "handle": handle, "role": "user", "text": "", "toolUses": [], "toolResults": [{ "tool_use_id": id, "text": "ok" }] })
}

fn said(handle: &str, role: &str, text: &str) -> Value {
    json!({ "handle": handle, "role": role, "text": text, "toolUses": [] })
}

fn event(messages: Vec<Value>) -> Value {
    json!({ "trigger": "auto", "messages": messages })
}

/// A job at its third step: the summary covers up to the first step's result.
fn job() -> Vec<Value> {
    vec![
        said("u1", "user", "do ten steps"),
        call("a1", "t1"),
        result("r1", "t1"),
        call("a2", "t2"),
        result("r2", "t2"),
        call("a3", "t3"),
        result("r3", "t3"),
    ]
}

#[test]
fn between_two_steps_every_message_since_the_summary_is_kept() {
    assert_eq!(
        compact(Some(ready("r1")), event(job())).unwrap(),
        ["summary", "a2", "r2", "a3", "r3"]
    );
    // Nothing since: the summary alone.
    assert_eq!(
        compact(Some(ready("r3")), event(job())).unwrap(),
        ["summary"]
    );
}

#[test]
fn a_message_sent_during_the_job_is_kept() {
    let mut messages = job();
    messages.push(said("u2", "user", "and tell me when you are half way"));
    assert_eq!(
        compact(Some(ready("r2")), event(messages))
            .unwrap()
            .last()
            .unwrap(),
        "u2"
    );
}

#[test]
fn a_bare_compact_command_takes_the_summary_and_one_with_words_does_not() {
    let mut command = event(job());
    command["trigger"] = json!("manual");
    assert!(compact(Some(ready("r1")), command.clone()).is_some());
    command["instructions"] = json!("keep the file names");
    assert!(compact(Some(ready("r1")), command).is_none());
}

#[test]
fn an_unfinished_step_goes_the_usual_way() {
    // A tool still running, or waiting for an approval: its call has no result.
    let mut open = job();
    open.push(call("a4", "t4"));
    assert!(compact(Some(ready("r1")), event(open)).is_none());
    // A result whose call the summary replaced.
    let mut split = job();
    split.push(result("r0", "t0"));
    assert!(compact(Some(ready("r1")), event(split)).is_none());
}

#[test]
fn anything_unexpected_goes_the_usual_way() {
    assert!(compact(None, event(job())).is_none(), "nothing ready yet");
    assert!(
        compact(Some(ready("gone")), event(job())).is_none(),
        "the cut is not in this conversation"
    );
    let mut other = ready("r1");
    other["session"] = json!("another chat");
    assert!(compact(Some(other), event(job())).is_none());
    let mut subagent = event(job());
    subagent["agentId"] = json!("sub");
    assert!(compact(Some(ready("r1")), subagent).is_none());
    let mut full = job();
    full.push(said("u2", "user", &"x".repeat(28_000)));
    assert!(
        compact(Some(ready("r1")), event(full)).is_none(),
        "too much was said since for the summary to help"
    );
}

fn compacted_copy() -> String {
    [
        json!({ "type": "user", "uuid": "r1", "sessionId": "copy-id" }),
        json!({ "type": "system", "subtype": "compact_boundary", "uuid": "b", "sessionId": "copy-id" }),
        json!({ "type": "user", "uuid": "s", "isCompactSummary": true, "message": { "role": "user", "content":
            "This session is being continued from a previous conversation that ran out of context. Read /p/copy-id.jsonl for details." } }),
        json!({ "type": "attachment", "uuid": "f", "attachment": { "type": "file" }, "rendered": [{ "content": "Called Read on notes.txt" }] }),
        json!({ "type": "attachment", "uuid": "d", "attachment": { "type": "date" }, "rendered": [{ "content": "Today is Monday" }] }),
    ]
    .iter()
    .map(|row| format!("{row}\n"))
    .collect()
}

#[test]
fn the_summary_names_the_chat_and_keeps_the_files_claude_had_read() {
    let text = summary_text(&compacted_copy(), "r1", "copy-id", "chat-id", false).unwrap();
    assert!(text.contains("/p/chat-id.jsonl") && !text.contains("copy-id"));
    assert!(text.contains("Called Read on notes.txt"));
    assert!(!text.contains("Today is Monday"));
    assert!(!text.contains("Background commands"));
    let running = summary_text(&compacted_copy(), "r1", "copy-id", "chat-id", true).unwrap();
    assert!(running
        .contains("Background commands and agents started before this summary were not stopped"));
    // A copy that did not compact after the cut has no summary to give.
    assert!(summary_text(&compacted_copy(), "s", "copy-id", "chat-id", false).is_none());
}

#[test]
fn the_folders_come_and_go() {
    let root = tempfile::tempdir().unwrap();
    // A host that crashed; no process has this id.
    let crashed = root.path().join(format!("quick-compact/host-{}", i32::MAX));
    fs::create_dir_all(&crashed).unwrap();
    fs::write(crashed.join("ready.json"), "{}").unwrap();
    let in_place = InPlace::create(root.path()).unwrap();
    assert!(!crashed.exists());
    for (name, text) in PLUGIN_FILES {
        assert_eq!(
            fs::read_to_string(in_place.plugin().join(name)).unwrap(),
            text
        );
    }
    assert!(!in_place.loaded());
    fs::write(in_place.folder().join("loaded"), "1").unwrap();
    assert!(in_place.loaded());
    in_place.starting();
    assert!(!in_place.loaded(), "a restarted Claude has to say so again");
    let folder = in_place.folder().to_path_buf();
    in_place.remove();
    assert!(!folder.exists());
}

#[test]
fn only_our_summary_and_repeated_messages_are_hidden() {
    let summary = json!({ "type": "user", "rowSource": "hook", "message": { "content": "This session is being continued from a previous conversation" } });
    let repeated = json!({ "type": "assistant", "copyOf": "a1", "message": { "content": [] } });
    let prompt = json!({ "type": "user", "message": { "content": "This session is being continued from a previous conversation" } });
    let hook = json!({ "type": "user", "rowSource": "hook", "message": { "content": "Remember the tests" } });
    assert!(is_compaction_row(&summary) && is_compaction_row(&repeated));
    assert!(!is_compaction_row(&prompt) && !is_compaction_row(&hook));
}

#[test]
fn the_chat_shows_one_compaction_line_and_no_message_twice() {
    use crate::session_chat_decode_claude::{
        decode_claude_transcript_line, decode_claude_turn_lifecycle,
    };
    let rows = [
        json!({ "type": "system", "subtype": "compact_boundary", "uuid": "b", "parentUuid": null, "logicalParentUuid": "a2",
            "compactMetadata": { "trigger": "auto", "durationMs": 6 } }),
        json!({ "type": "user", "uuid": "s", "parentUuid": "b", "rowSource": "hook", "message": { "role": "user", "content":
            "This session is being continued from a previous conversation that ran out of context." } }),
        json!({ "type": "user", "uuid": "u1-again", "parentUuid": "s", "copyOf": "u1", "promptSource": "queued", "message": { "role": "user", "content": "and tell me when you are half way" } }),
        json!({ "type": "assistant", "uuid": "a2-again", "parentUuid": "u1-again", "copyOf": "a2", "message": { "role": "assistant", "stop_reason": "end_turn",
            "content": [{ "type": "text", "text": "Half way." }] } }),
        json!({ "type": "assistant", "uuid": "a3", "parentUuid": "a2-again", "message": { "role": "assistant", "stop_reason": "end_turn",
            "content": [{ "type": "text", "text": "All done." }] } }),
    ];
    let shown: Vec<String> = rows
        .iter()
        .filter_map(|row| decode_claude_transcript_line(&row.to_string(), "row"))
        .map(|message| message.id)
        .collect();
    assert_eq!(shown, ["b", "a3"]);
    let ended: Vec<String> = rows
        .iter()
        .filter_map(|row| decode_claude_turn_lifecycle(&row.to_string(), "row"))
        .map(|turn| turn.turn_id)
        .collect();
    assert_eq!(ended, ["a3"], "neither a new message nor a stop");
}

#[test]
fn the_next_summary_starts_from_the_conversation_after_the_switch() {
    use crate::acp::claude_prepared_compaction::cut_point;
    let call = |uuid: &str, parent: &str, id: &str| {
        json!({ "type": "assistant", "uuid": uuid, "parentUuid": parent, "message": { "id": format!("m-{id}"), "stop_reason": "tool_use",
            "content": [{ "type": "tool_use", "id": id }] } })
    };
    let answer = |uuid: &str, parent: &str, id: &str| json!({ "type": "user", "uuid": uuid, "parentUuid": parent, "message": { "content": [{ "type": "tool_result", "tool_use_id": id }] } });
    let again = |mut row: Value, of: &str| {
        row["copyOf"] = json!(of);
        row
    };
    let mut rows = vec![
        json!({ "type": "user", "uuid": "u1", "parentUuid": null, "message": { "content": "go" } }),
        // Never answered, and replaced by the summary.
        call("a0", "u1", "t0"),
        call("a1", "a0", "t1"),
        answer("r1", "a1", "t1"),
        json!({ "type": "system", "subtype": "compact_boundary", "uuid": "b", "parentUuid": null }),
        json!({ "type": "user", "uuid": "s", "parentUuid": "b", "rowSource": "hook", "message": { "content":
            "This session is being continued from a previous conversation" } }),
        again(call("a1-again", "s", "t1"), "a1"),
        // Claude points it at the first writing of its call.
        again(answer("r1-again", "a1", "t1"), "r1"),
        call("a2", "r1-again", "t2"),
        answer("r2", "a2", "t2"),
    ];
    let text = |rows: &[Value]| {
        rows.iter()
            .map(|row| format!("{row}\n"))
            .collect::<String>()
    };
    assert_eq!(cut_point(&text(&rows)).as_deref(), Some("r2"));
    rows.push(call("a3", "r2", "t3"));
    assert_eq!(
        cut_point(&text(&rows)).as_deref(),
        Some("r2"),
        "a running step is left out"
    );
}
