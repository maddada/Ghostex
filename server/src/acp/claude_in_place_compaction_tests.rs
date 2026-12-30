use rquickjs::{Context, Promise, Runtime};

use super::*;

/// What the plugin's `session.compact` hook did.
struct Ran {
    /// `None` when it left the compaction to Claude (`next(e)`), else each message handed back
    /// (its handle, or `summary`).
    messages: Option<Vec<String>>,
    /// What it told the chat, oldest first.
    said: Vec<String>,
    /// The programs it waited for.
    waited_for: Vec<Vec<String>>,
}

fn compact(ready: Option<Value>, event: Value) -> Option<Vec<String>> {
    let files = match ready {
        Some(ready) => json!({ "/hand/ready.json": ready.to_string() }),
        None => json!({}),
    };
    run(files, json!({}), event).messages
}

/// Runs the hook the way Claude Code does, on the hand-over folder `files`. `arriving` are the
/// files that are there once the program it waits for has ended.
fn run(files: Value, arriving: Value, event: Value) -> Ran {
    let source = include_str!("claude_quick_compact_plugin/register.js")
        .replace("export const register", "globalThis.register");
    let script = format!(
        r#"
        const files = {files};
        const said = [];
        const waited = [];
        const hooks = {{}};
        register((name, hook) => {{ hooks[name] = hook }});
        const $ = {{
            env: {{ get: async name => name === 'GHOSTEX_QUICK_COMPACT_DIR' ? '/hand' : undefined }},
            session: {{ id: async () => 'chat' }},
            fs: {{
                exists: async path => path in files,
                read: async path => {{
                    if (typeof files[path] !== 'string') throw new Error('ENOENT');
                    return files[path];
                }},
                write: async (path, text) => {{
                    files[path] = text;
                    if (path === '/hand/said') said.push(text);
                }},
            }},
            process: {{
                run: async argv => {{
                    waited.push(argv);
                    Object.assign(files, {arriving});
                    return {{ exitCode: 0 }};
                }},
            }},
        }};
        hooks['session.compact']($, {event}, async () => 'usual').then(
            result => JSON.stringify({{
                messages: result === 'usual'
                    ? null
                    : result.messages.map(m => m.handle ?? (m.text === 'the summary' ? 'summary' : '?')),
                said,
                waited,
            }}),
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
    let answer: Value = serde_json::from_str(&answer).expect(&answer);
    Ran {
        messages: serde_json::from_value(answer["messages"].clone()).unwrap(),
        said: serde_json::from_value(answer["said"].clone()).unwrap(),
        waited_for: serde_json::from_value(answer["waited"].clone()).unwrap(),
    }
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

/// The hand-over folder while a summary is being written.
fn under_way() -> Value {
    json!({ "/hand/preparing": "1", "/hand/wait.json": r#"["gx","wait","/hand"]"# })
}

#[test]
fn a_summary_still_being_written_is_waited_for() {
    let arrived = json!({ "/hand/ready.json": ready("r1").to_string() });
    let ran = run(under_way(), arrived, event(job()));
    assert_eq!(ran.waited_for, [["gx", "wait", "/hand"]]);
    assert_eq!(
        ran.messages.unwrap(),
        ["summary", "a2", "r2", "a3", "r3"],
        "every message since the summary was started is kept"
    );
    assert_eq!(ran.said, ["waits", "took"]);

    // It failed, or took too long: Claude writes one after all.
    let ran = run(under_way(), json!({}), event(job()));
    assert!(ran.messages.is_none());
    assert_eq!(ran.said, ["waits", "none"]);
}

#[test]
fn the_chat_hears_why_claude_writes_a_summary_itself() {
    let said = |files: Value, event: Value| {
        let ran = run(files, json!({}), event);
        assert!(ran.messages.is_none() && ran.waited_for.is_empty());
        ran.said.last().and_then(|word| Said::of(word)).unwrap()
    };
    let files = |cut: &str| json!({ "/hand/ready.json": ready(cut).to_string() });
    assert_eq!(said(json!({}), event(job())), Said::NoneReady);
    assert_eq!(said(files("gone"), event(job())), Said::Moved);
    let mut words = event(job());
    words["trigger"] = json!("manual");
    words["instructions"] = json!("keep the file names");
    assert_eq!(said(under_way(), words), Said::Words);
    for why in [Said::Waits, Said::NoneReady, Said::Words, Said::Moved] {
        assert!(why.label().is_some() && why.why_written().is_some());
    }
}

#[test]
fn a_kept_summary_is_found_by_its_own_chat_only() {
    let root = tempfile::tempdir().unwrap();
    let kept = Kept {
        offer: Offer {
            session: "chat-1".to_string(),
            cut: "r1".to_string(),
            summary: "the summary".to_string(),
            threshold: 100,
        },
        model: Some("opus".to_string()),
        effort: None,
        after_tokens: 5,
        tokens_at_cut: 70,
    };
    let in_place = InPlace::create(root.path()).unwrap();
    in_place.keep(&kept).unwrap();
    in_place.remove();
    // The chat's next host.
    let in_place = InPlace::create(root.path()).unwrap();
    assert_eq!(in_place.kept("chat-1"), Some(kept));
    assert_eq!(in_place.kept("chat-2"), None);
    assert_eq!(in_place.kept("../chat-1"), None);
    in_place.forget("chat-1");
    assert_eq!(in_place.kept("chat-1"), None);
}

#[test]
fn the_folders_come_and_go() {
    let root = tempfile::tempdir().unwrap();
    // A host that crashed; no process has this id.
    let crashed = root.path().join(format!("quick-compact/host-{}", i32::MAX));
    fs::create_dir_all(&crashed).unwrap();
    for name in HANDED_FILES {
        fs::write(crashed.join(name), "{}").unwrap();
    }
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
    in_place.preparing(true);
    assert!(folder.join("preparing").is_file() && folder.join("wait.json").is_file());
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

/// Ghostex takes a summary back (another model, Quick Compact turned off, the host ending) while
/// the hook is between looking and reading: the file is listed, and reading it fails.
#[test]
fn a_summary_taken_back_at_the_last_moment_leaves_the_compaction_to_claude() {
    for files in [
        json!({ "/hand/ready.json": null }),
        json!({ "/hand/ready.json": "{\"session\":" }),
        json!({ "/hand/preparing": "1", "/hand/wait.json": null }),
    ] {
        let ran = run(files.clone(), json!({}), event(job()));
        assert_eq!(ran.messages, None, "{files}");
        assert_eq!(ran.said, ["none"], "{files}");
        assert!(ran.waited_for.is_empty(), "{files}");
    }
}
