//! What arrives while the agent's calls run holds only itself, and every result joins its call
//! (CDXC:SessionChat 2026-12-23 in `transcript/late_results.rs`).

use ghostex_gx_chat_core::state::ChatRow;
use ghostex_gx_chat_core::transcript::published_pages::{
    with_published_page_rows, PublishedPageMark, PublishedPagesKey,
};
use ghostex_gx_chat_core::{ChatContext, ChatState};
use serde_json::{json, Value};
use std::sync::Arc;

/// 23 Dec 2026 13:07:00 UTC, the minute of the report.
const T0: i64 = 1_798_031_220_000;

fn row(id: &str, role: &str, seconds: i64, blocks: Value) -> ChatRow {
    Arc::new(
        serde_json::from_value(json!({
            "id": id, "role": role, "timestamp": T0 + seconds * 1_000, "source": "transcript",
            "blocks": blocks,
        }))
        .expect("a chat row"),
    )
}

fn text(id: &str, role: &str, seconds: i64, words: &str) -> ChatRow {
    row(
        id,
        role,
        seconds,
        json!([{ "type": "text", "text": words }]),
    )
}

fn call(id: &str, seconds: i64) -> ChatRow {
    let block = json!([{ "type": "tool-call", "name": "Bash", "callId": id,
        "input": { "command": format!("run {id}"), "description": format!("Do {id}") } }]);
    row(&format!("{id}-call"), "assistant", seconds, block)
}

fn result(id: &str, seconds: i64) -> ChatRow {
    let block = json!([{ "type": "tool-result", "callId": id, "output": format!("{id} done") }]);
    row(&format!("{id}-result"), "tool", seconds, block)
}

fn page(id: &str, seconds: i64, asks: bool) -> PublishedPageMark {
    PublishedPageMark {
        id: id.repeat(32),
        title: "Free computers: ready to merge?".into(),
        url: format!("http://127.0.0.1:1/visual/{}", id.repeat(32)),
        source: None,
        tags: if asks { vec!["Q1".into()] } else { Vec::new() },
        awaits_seen: !asks,
        waits: false,
        thread_title: "Free computers for agents (build)".into(),
        thread_ref: "P1:G1".into(),
        thread_agent: String::new(),
        at_ms: T0 + seconds * 1_000,
    }
}

fn with_pages(mut rows: Vec<ChatRow>, marks: Vec<PublishedPageMark>) -> Vec<ChatRow> {
    for (at, row) in rows.iter_mut().enumerate() {
        Arc::make_mut(row).byte_offset = Some(at as u64 * 100);
    }
    let key = PublishedPagesKey {
        marks,
        ..Default::default()
    };
    with_published_page_rows(rows, &key)
}

fn agent_message(id: &str, seconds: i64) -> ChatRow {
    text(
        id,
        "user",
        seconds,
        "All built.\n\nMessage from another agent\nAgent: Claude\nSession: Thread\nSession ID: G1\nAgent ID: claude\nAgent Session ID: x\nReply to: S1:P1:G1",
    )
}

#[derive(Clone, Copy, Default)]
struct View {
    summary: bool,
    working: bool,
}

fn show(state: &mut ChatState, rows: Vec<ChatRow>, view: View) -> Vec<Value> {
    state.session.agent = Some("claude".into());
    state.core.controller_started = true;
    state.transcript_view.summary_mode = view.summary;
    state.session.server_working = view.working;
    state.messages.composed = rows.clone();
    state.messages.list = rows;
    state.messages.compose_generation += 1;
    let context = ChatContext {
        now_ms: (T0 + 3_600_000) as f64,
        ..Default::default()
    };
    ghostex_gx_chat_core::transcript::rows::refresh(state, &context);
    while ghostex_gx_chat_core::transcript::rows::advance(state, &context) {}
    ghostex_gx_chat_core::transcript::rows::rows(state, &context)
        .iter()
        .map(|item| serde_json::to_value(item).unwrap())
        .collect()
}

fn opened(rows: Vec<ChatRow>, view: View) -> Vec<Value> {
    show(&mut ChatState::default(), rows, view)
}

/// Every drawn row of `item`, in the order it draws them.
fn drawn(item: &Value) -> Vec<&Value> {
    let mut rows = Vec::new();
    for key in ["message", "user"] {
        rows.extend(item.get(key).filter(|row| row.is_object()));
    }
    for key in ["work", "artifacts"] {
        rows.extend(item[key].as_array().into_iter().flatten());
    }
    rows.extend(item.get("final").filter(|row| row.is_object()));
    rows
}

/// "id[c1+ c2?]" per drawn row: its calls, `+` with a result, `?` without one, and `RESULT` for a
/// result with no call.
fn shape(items: &[Value]) -> Vec<String> {
    items
        .iter()
        .flat_map(drawn)
        .map(|row| {
            let tools: Vec<String> = row["tools"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|tool| {
                    if tool["hasCall"] != true {
                        return "RESULT".to_string();
                    }
                    let mark = if tool["status"] == "done" { "+" } else { "?" };
                    let words = tool.to_string();
                    let id = words.split("Do ").nth(1).unwrap_or("?");
                    let id: String = id.chars().take_while(|c| c.is_alphanumeric()).collect();
                    format!("{id}{mark}")
                })
                .collect();
            let id = row["id"].as_str().unwrap_or_default();
            let id = if id.starts_with("published-page:") {
                "page"
            } else {
                id
            };
            format!("{id}[{}]", tools.join(" "))
        })
        .collect()
}

/// The rows of the coordinator chat in the report, at their times: three sends at once, the
/// thread's page before two of them had answered, then one more command and the reply.
fn reported_moment() -> Vec<ChatRow> {
    with_pages(
        vec![
            text("u1", "user", -329, "please rebuild ghostex on my machines"),
            call("orders", -12),
            result("orders", 23),
            call("macbook", 26),
            call("windows", 27),
            call("mac16", 30),
            result("macbook", 34),
            result("windows", 52),
            result("mac16", 71),
            call("attach", 73),
            result("attach", 92),
            text(
                "a1",
                "assistant",
                95,
                "All four computers are getting today's version.",
            ),
        ],
        vec![page("a", 40, true)],
    )
}

#[test]
fn a_threads_page_that_lands_while_commands_run_holds_only_itself() {
    let mut rows = reported_moment();
    let finished = opened(rows.clone(), View::default());
    assert_eq!(
        shape(&finished),
        [
            "u1[]",
            "orders-call[orders+ macbook+ windows+ mac16+ attach+]",
            "page[]",
            "a1[]"
        ],
        "one card of the turn's calls in its fold, the page beside it"
    );
    // While the turn runs, what started after the page is drawn after it.
    rows.pop();
    let working = View {
        working: true,
        ..View::default()
    };
    assert_eq!(
        shape(&opened(rows, working)),
        [
            "u1[]",
            "orders-call[orders+ macbook+ windows+ mac16+]",
            "page[]",
            "attach-call[attach+]"
        ]
    );
}

#[test]
fn a_status_page_and_several_pages_hold_only_themselves() {
    let rows = with_pages(
        vec![
            text("u1", "user", 0, "Go"),
            text("w1", "assistant", 1, "Starting three."),
            call("c1", 2),
            call("c2", 3),
            result("c1", 6),
            result("c2", 9),
            call("c3", 10),
        ],
        vec![page("a", 4, false), page("b", 5, true), page("c", 7, false)],
    );
    let working = View {
        working: true,
        ..View::default()
    };
    assert_eq!(
        shape(&opened(rows, working)),
        [
            "u1[]",
            "w1[c1+ c2+]",
            "page[]",
            "page[]",
            "page[]",
            "c3-call[c3?]"
        ]
    );
}

/// The newest running call stays the live card on either side of a page.
#[test]
fn the_running_card_is_the_agents_own_beside_a_page() {
    use ghostex_gx_chat_core::transcript::tool_card::live_card_id;
    let before = vec![
        text("u1", "user", 0, "Go"),
        text("w1", "assistant", 1, "Starting."),
        call("c1", 2),
    ];
    let rows = with_pages(before.clone(), vec![page("a", 4, true)]);
    assert_eq!(live_card_id(&rows, true).as_deref(), Some("w1"));
    let mut after = before;
    after.extend([result("c1", 6), call("c2", 7), call("c3", 8)]);
    let rows = with_pages(after, vec![page("a", 4, true)]);
    assert_eq!(live_card_id(&rows, true).as_deref(), Some("c2-call"));
}

/// Whatever comes between a call and its result, the call has it, in every view.
#[test]
fn a_result_joins_its_call_across_whatever_arrived_between_them() {
    let system = |words: &str| {
        text(
            "m",
            "user",
            4,
            &format!("<ghostex-system>\n{words}\n</ghostex-system>"),
        )
    };
    let between = [
        (
            "the user's own message",
            text("m", "user", 4, "wait, also the phone"),
        ),
        ("another agent's message", agent_message("m", 4)),
        ("a Ghostex note", system("W1 is done.")),
        (
            "words of the agent",
            text("m", "assistant", 4, "Two are running."),
        ),
        ("a thought", text("m", "reasoning", 4, "Next, the phone.")),
        (
            "a helper's report",
            text(
                "m",
                "user",
                4,
                "<agent-message from=\"a1\">Found it.</agent-message>",
            ),
        ),
        (
            "a page's answers",
            text(
                "m",
                "user",
                4,
                "```answers\n{\"id\":\"aaaa\",\"answers\":{\"Q1\":\"Yes\"}}\n```",
            ),
        ),
    ];
    for (case, arrived) in between {
        for summary in [false, true] {
            for working in [false, true] {
                let mut rows = vec![
                    text("u1", "user", 0, "Go"),
                    call("c1", 1),
                    call("c2", 2),
                    arrived.clone(),
                    result("c1", 6),
                    result("c2", 9),
                    call("c3", 10),
                    result("c3", 11),
                ];
                if !working {
                    rows.push(text("a1", "assistant", 12, "Done."));
                }
                let items = opened(with_pages(rows, Vec::new()), View { summary, working });
                let words = serde_json::to_string(&shape(&items)).unwrap();
                assert!(!words.contains("RESULT"), "{case}: {words}");
                for id in ["c1+", "c2+", "c3+"] {
                    assert!(words.contains(id), "{case}: {words}");
                }
            }
        }
    }
}

/// Words written while a call ran stay commentary when a harness row follows the result.
#[test]
fn a_harness_row_after_a_late_result_does_not_make_a_reply_of_the_words_before() {
    let rows = with_pages(
        vec![
            text("u1", "user", 0, "Go"),
            call("c1", 1),
            text("w1", "assistant", 2, "While that runs, one note."),
            result("c1", 6),
            text(
                "n1",
                "user",
                7,
                "<task-notification>\n<task-id>b1</task-id>\n<status>completed</status>\n<summary>Background command \"Build\" completed</summary>\n</task-notification>",
            ),
            call("c2", 8),
            result("c2", 9),
            text("a1", "assistant", 12, "Done."),
        ],
        Vec::new(),
    );
    let items = opened(rows, View::default());
    let turns = items.iter().filter(|item| item["work"].is_array()).count();
    assert_eq!(turns, 1, "one turn: {:?}", shape(&items));
    assert!(!shape(&items).join(" ").contains("RESULT"));
}

/// The same with a thread's Live page between the result and the harness row, which the wake looks
/// past.
#[test]
fn a_page_before_the_harness_row_does_not_make_a_reply_of_the_words_either() {
    let rows = with_pages(
        vec![
            text("u1", "user", 0, "Go"),
            call("c1", 1),
            text("w1", "assistant", 2, "While that runs, one note."),
            result("c1", 6),
            text(
                "n1",
                "user",
                9,
                "<task-notification>\n<task-id>b1</task-id>\n<status>completed</status>\n<summary>Background command \"Build\" completed</summary>\n</task-notification>",
            ),
            call("c2", 10),
            result("c2", 11),
            text("a1", "assistant", 12, "Done."),
        ],
        vec![page("a", 7, false)],
    );
    let items = opened(rows, View::default());
    let turns = items.iter().filter(|item| item["work"].is_array()).count();
    assert_eq!(turns, 1, "one turn: {:?}", shape(&items));
    assert!(!shape(&items).join(" ").contains("RESULT"));
}

/// A prompt that opened a turn of its own keeps the call before it in the turn that made it.
#[test]
fn a_call_stays_in_its_own_turn_when_a_later_prompt_came_before_its_result() {
    let rows = with_pages(
        vec![
            text("u1", "user", 0, "Go"),
            call("c1", 1),
            text("a1", "assistant", 2, "Started it."),
            text("u2", "user", 60, "And this?"),
            text("w1", "assistant", 62, "One note."),
            result("c1", 66),
            text(
                "n1",
                "user",
                70,
                "<task-notification>\n<task-id>b1</task-id>\n<status>completed</status>\n<summary>Background command \"Build\" completed</summary>\n</task-notification>",
            ),
            text("a2", "assistant", 72, "Done."),
        ],
        Vec::new(),
    );
    let words = shape(&opened(rows, View::default())).join(" ");
    let (call, prompt) = (words.find("c1+"), words.find("u2"));
    assert!(call.is_some() && call < prompt, "{words}");
    assert!(!words.contains("RESULT"), "{words}");
}

/// Grok names no call ids: its results join their calls in order, live and reopened.
#[test]
fn results_without_ids_join_their_calls_across_a_page() {
    let unnamed = |row: ChatRow| {
        let mut value = serde_json::to_value(&*row).unwrap();
        value["blocks"][0].as_object_mut().unwrap().remove("callId");
        Arc::new(serde_json::from_value(value).unwrap())
    };
    let rows: Vec<ChatRow> = vec![
        text("u1", "user", 0, "Go"),
        unnamed(call("c1", 1)),
        unnamed(call("c2", 2)),
        unnamed(result("c1", 6)),
        unnamed(result("c2", 7)),
        unnamed(call("c3", 8)),
        unnamed(result("c3", 9)),
        text("a1", "assistant", 12, "Done."),
    ];
    let mut live = ChatState::default();
    for count in 5..=rows.len() {
        let view = View {
            summary: false,
            working: count < rows.len(),
        };
        let list = with_pages(rows[..count].to_vec(), vec![page("a", 4, false)]);
        let kept = show(&mut live, list.clone(), view);
        let fresh = opened(list, view);
        assert_eq!(kept, fresh, "{count} rows");
        let words = shape(&fresh).join(" ");
        assert!(!words.contains("RESULT"), "{words}");
        assert!(count < rows.len() || words.contains("c1+"), "{words}");
        assert!(count < rows.len() || words.contains("c2+"), "{words}");
    }
}

/// The rows arriving one by one draw, at every step, what opening the chat then draws.
fn live_is_reopened(cases: std::ops::Range<u64>, steps: usize, from: usize) {
    // A small fixed generator: the cases are the same on every run.
    let mut seed = 0x2545_f491_4f6c_dd1du64 + cases.start;
    let mut next = |below: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % below
    };
    for case in cases {
        let mut rows = vec![text("u0", "user", 0, "Go")];
        let mut pages = Vec::new();
        let mut open: Vec<String> = Vec::new();
        for step in 1..steps {
            let at = step as i64 * 3;
            match next(12) {
                0..=3 => {
                    let id = format!("c{step}");
                    rows.push(call(&id, at));
                    open.push(id);
                }
                4..=7 if !open.is_empty() => {
                    let id = open.remove(next(open.len() as u64) as usize);
                    rows.push(result(&id, at));
                }
                8 if steps < 60 || next(6) == 0 => {
                    rows.push(text(&format!("u{step}"), "user", at, "One more thing"));
                }
                9 => pages.push(page(
                    &char::from(b'a' + (step % 6) as u8).to_string(),
                    at,
                    step % 2 == 0,
                )),
                10 => rows.push(agent_message(&format!("m{step}"), at)),
                _ => rows.push(text(&format!("w{step}"), "assistant", at, "Going on.")),
            }
        }
        pages.sort_by_key(|page| page.id.clone());
        pages.dedup_by_key(|page| page.id.clone());
        for summary in [false, true] {
            let mut live = ChatState::default();
            for count in from..=rows.len() {
                let newest = rows[count - 1].timestamp.unwrap();
                let seen: Vec<_> = pages
                    .iter()
                    .filter(|page| page.at_ms <= newest)
                    .cloned()
                    .collect();
                let list = with_pages(rows[..count].to_vec(), seen);
                let view = View {
                    summary,
                    working: count < rows.len(),
                };
                let kept = show(&mut live, list.clone(), view);
                let fresh = opened(list, view);
                assert_eq!(kept, fresh, "case {case}, {count} rows, summary {summary}");
                let words = shape(&fresh).join(" ");
                assert!(!words.contains("RESULT"), "case {case}: {words}");
            }
        }
    }
}

#[test]
fn the_live_chat_is_the_reopened_one_at_every_row() {
    live_is_reopened(0..12, 30, 1);
}

/// Long enough that the running turn settles its older rows into chunks (`settled.rs`).
#[test]
fn a_long_running_turn_is_the_reopened_one_at_every_row() {
    live_is_reopened(100..103, 110, 60);
}
