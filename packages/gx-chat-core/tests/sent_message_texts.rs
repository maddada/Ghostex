//! The card of a sent message whose command does not show its text asks gxserver for the text that
//! went out (`transcript/sent_texts.rs`), from the moment the user asked "wtf is this? why can't i
//! see it?" about: `coordinator start-thread` with a brief joined from two files.

use ghostex_gx_chat_core::transcript::{rows, sent_texts};
use ghostex_gx_chat_core::Effect;
use ghostex_gx_chat_core::RpcOutcome;
use ghostex_gx_chat_core::{ChatContext, ChatState, TranscriptItem};
use ghostex_gx_protocol::ChatMessage;
use serde_json::{json, Value};

const T0: i64 = 1_798_022_600_000;
const THREAD: &str = "S1u:P2alb:G8free";

const START: &str = "cd /home/me/pm-briefs && { cat which-free.md; echo; cat shared-rules.md; } > /tmp/brief.md && ghostex coordinator start-thread --agent claude --title 'Which computers are free (page)' --body-file /tmp/brief.md 2>&1 | tail -3";
const STARTED: &str =
    "Started thread \"Which computers are free (page)\" (S1u:P2alb:G8free). You will get a report.\n";

fn message(value: Value) -> ChatMessage {
    serde_json::from_value(value).expect("a chat message")
}

fn said(id: &str, role: &str, at: i64, text: &str) -> ChatMessage {
    message(json!({
        "id": id, "role": role, "timestamp": at, "source": "transcript",
        "blocks": [{ "type": "text", "text": text }],
    }))
}

fn call(id: &str, at: i64, command: &str, output: Option<&str>) -> Vec<ChatMessage> {
    let mut rows = vec![message(json!({
        "id": id, "role": "assistant", "timestamp": at, "source": "transcript",
        "blocks": [{ "type": "tool-call", "name": "Bash", "callId": id,
                     "input": { "command": command } }],
    }))];
    if let Some(output) = output {
        rows.push(message(json!({
            "id": format!("{id}-result"), "role": "tool", "timestamp": at + 2_000,
            "source": "transcript",
            "blocks": [{ "type": "tool-result", "callId": id, "output": output }],
        })));
    }
    rows
}

fn context(at: i64) -> ChatContext {
    ChatContext {
        now_ms: at as f64,
        ..Default::default()
    }
}

/// A chat whose agent ran `calls`, drawn once.
fn chat(calls: Vec<ChatMessage>) -> ChatState {
    let mut rows = vec![said("u1", "user", T0, "Which computers are free?")];
    rows.extend(calls);
    rows.push(said("a1", "assistant", T0 + 60_000, "Asked."));
    for (at, row) in rows.iter_mut().enumerate() {
        row.byte_offset.get_or_insert(at as u64 * 100);
    }
    let shared: Vec<_> = rows.into_iter().map(std::sync::Arc::new).collect();
    let mut state = ChatState::default();
    state.identity.project_id = "P2alb".into();
    state.identity.session_id = "G6vgz".into();
    state.session.agent = Some("claude".into());
    state.messages.composed = shared.clone();
    state.messages.list = shared;
    rows::refresh(&mut state, &context(T0 + 90_000));
    state
}

fn cards(state: &ChatState) -> Vec<Value> {
    let mut cards = Vec::new();
    for item in rows::rows(state, &context(T0 + 90_000)) {
        match item {
            TranscriptItem::Message { message } => cards.extend(
                message["sentMessages"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .cloned(),
            ),
            TranscriptItem::CompletedWork { sent_messages, .. } => cards.extend(sent_messages),
            _ => {}
        }
    }
    cards
}

fn body(state: &ChatState) -> String {
    let cards = cards(state);
    assert_eq!(cards.len(), 1);
    cards[0]["body"].as_str().unwrap_or_default().to_string()
}

/// The one read the chat asks for now, with its sends.
fn asked(state: &mut ChatState, at: i64) -> Option<(u64, Vec<Value>)> {
    match &sent_texts::ask_missing(state, &context(at))[..] {
        [] => None,
        [Effect::SendRpc {
            request_id,
            method,
            params,
        }] => {
            assert_eq!(method.as_str(), "readSentAgentMessages");
            Some((*request_id, params["sends"].as_array().unwrap().clone()))
        }
        other => panic!("one read, not {other:?}"),
    }
}

fn answer(state: &mut ChatState, request: u64, messages: Value) {
    let outcome = RpcOutcome::Ok {
        result: json!({ "messages": messages }),
    };
    assert!(sent_texts::settle(
        state,
        request,
        &outcome,
        &context(T0 + 90_000)
    ));
    rows::refresh(state, &context(T0 + 90_000));
}

#[test]
fn a_thread_started_from_joined_files_shows_the_brief_that_went_out() {
    let mut state = chat(call("c1", T0 + 1_000, START, Some(STARTED)));
    assert_eq!(body(&state), "Getting the text of this message…");
    let (request, sends) = asked(&mut state, T0 + 90_000).expect("a read");
    assert_eq!(sends.len(), 1);
    let send = &sends[0];
    assert_eq!(
        (
            send["key"].as_str(),
            send["to"].as_str(),
            send["kind"].as_str(),
            send["named"].as_bool(),
            send["nearestMs"].as_i64()
        ),
        (Some("c1#0"), Some(THREAD), Some("start"), Some(true), None)
    );
    // One read at a time.
    assert!(asked(&mut state, T0 + 90_000).is_none());

    let brief = "W900 **Which computers are free**\n\nShow a page.\n\n".to_string()
        + &"A rule every thread follows, in a line of its own.\n\n".repeat(60);
    answer(
        &mut state,
        request,
        json!({ "c1#0": { "text": brief.trim() } }),
    );
    let card = cards(&state).remove(0);
    assert!(card["body"].as_str().unwrap().starts_with("W900 **Which"));
    assert!(card["markdown"]
        .as_str()
        .unwrap()
        .contains("Which computers are free"));
    // A long one folds as any sent message does.
    assert!(card["card"]["preview"].is_string());
    assert_eq!(card["card"]["status"]["label"], "Delivered");
    assert!(asked(&mut state, T0 + 900_000).is_none());
}

/// As it really ran: the command first writes one of the two files, and keeps only the status and
/// the thread's reference of the output, beside another send in the same command.
#[test]
fn a_filtered_output_still_names_the_thread_it_started() {
    let command = "cat > machine-availability.md <<'E'\n# Live page: free computers\nE\ncat machine-availability.md common.md > /tmp/ma.md\nW=$(ghostex coordinator item add \"Page\" | head -1)\nghostex agents send S90:P9w0d:G9fp2 \"Please check.\" | grep -oE '\"status\":\"[a-z]+\"'\ntimeout 115 ghostex coordinator start-thread --revision $rev --rule default --worktree --title \"Which computers are free (page)\" --body-file /tmp/ma.md --work large --item $W 2>&1 | tail -3 | grep -oE '\"status\":\"[a-z]+\"|\"to\":\"[^\"]+\"|rror.*'";
    let output = "item W867\n\"status\":\"delivered\"\n\"status\":\"started\"\n\"to\":\"S1u:P2alb:G8free\"\nTurn check: 2 to fix.\n";
    let mut state = chat(call("c1", T0 + 1_000, command, Some(output)));
    let shown = cards(&state);
    assert_eq!(shown.len(), 2);
    assert_eq!(shown[0]["body"], "Please check.");
    assert_eq!(shown[1]["card"]["status"]["label"], "Delivered");
    let (_, sends) = asked(&mut state, T0 + 90_000).expect("a read");
    assert_eq!(sends.len(), 1);
    assert_eq!(
        (
            sends[0]["to"].as_str(),
            sends[0]["named"].as_bool(),
            sends[0]["nearestMs"].as_i64()
        ),
        (Some(THREAD), Some(true), None)
    );
}

/// The settled turns are built again for the text, exactly as a whole build draws them.
#[test]
fn a_settled_turns_card_gets_its_text_too() {
    let mut calls = call("c1", T0 + 1_000, START, Some(STARTED));
    calls.push(said("a0", "assistant", T0 + 5_000, "Started."));
    calls.push(said("u2", "user", T0 + 6_000, "Thanks."));
    calls.push(said("a2", "assistant", T0 + 7_000, "Sure."));
    calls.push(said("u3", "user", T0 + 8_000, "And now?"));
    let mut state = chat(calls);
    let (request, _) = asked(&mut state, T0 + 90_000).expect("a read");
    answer(
        &mut state,
        request,
        json!({ "c1#0": { "text": "The brief." } }),
    );
    assert_eq!(body(&state), "The brief.");
    let mut whole = state.clone();
    whole.transcript_view.items = Default::default();
    whole.transcript_view.settled = None;
    assert_eq!(cards(&state), cards(&whole));
}

#[test]
fn a_text_that_is_not_there_says_so_and_links_the_other_chat() {
    for (state_word, starts) in [
        ("missing", "Ghostex couldn't find the text of this message."),
        ("waiting", "This message hasn't reached the other chat yet."),
        (
            "offline",
            "The computer this message went to isn't connected",
        ),
    ] {
        let mut state = chat(call("c1", T0 + 1_000, START, Some(STARTED)));
        let (request, _) = asked(&mut state, T0 + 90_000).expect("a read");
        answer(
            &mut state,
            request,
            json!({ "c1#0": { "state": state_word } }),
        );
        let card = cards(&state).remove(0);
        let shown = card["body"].as_str().unwrap();
        assert!(shown.starts_with(starts), "{shown}");
        assert!(!shown.contains("set by a script"));
        let link = &card["markdownReferences"][0];
        assert_eq!(
            (link["kind"].as_str(), link["sessionId"].as_str()),
            (Some("session"), Some("G8free"))
        );
        // Asked again only for a text that may still come, and not at once.
        assert!(asked(&mut state, T0 + 91_000).is_none());
        assert_eq!(
            asked(&mut state, T0 + 200_000).is_some(),
            state_word != "missing"
        );
    }
}

/// An older gxserver refuses the read: the honest line, no error on the chat, and a few tries.
#[test]
fn an_older_ghostex_leaves_the_honest_line() {
    let mut state = chat(call("c1", T0 + 1_000, START, Some(STARTED)));
    let (request, _) = asked(&mut state, T0 + 90_000).expect("a read");
    let refused = RpcOutcome::Err {
        message: "Unknown endpoint.".into(),
        code: Some("notFound".into()),
        endpoint: None,
    };
    assert!(sent_texts::settle(
        &mut state,
        request,
        &refused,
        &context(T0 + 90_000)
    ));
    rows::refresh(&mut state, &context(T0 + 90_000));
    assert!(body(&state).starts_with("Ghostex couldn't find the text"));
}

#[test]
fn a_text_the_command_shows_is_never_asked_for() {
    let mut state = chat(call(
        "c1",
        T0 + 1_000,
        "ghostex agents send S1u:P2alb:G8free 'It costs $5, see `ghostex guide`.'",
        Some("{\"ok\":true,\"status\":\"delivered\",\"to\":\"S1u:P2alb:G8free\",\"sendRequestId\":\"r1\"}"),
    ));
    assert!(asked(&mut state, T0 + 90_000).is_none());
    assert_eq!(body(&state), "It costs $5, see `ghostex guide`.");
}

/// A call still running has sent nothing yet, so nothing is asked.
#[test]
fn a_running_send_is_asked_about_once_it_answered() {
    let mut state = chat(call("c1", T0 + 1_000, START, None));
    assert!(asked(&mut state, T0 + 90_000).is_none());
    assert_eq!(
        body(&state),
        "The text shows here once the message is sent."
    );
}

/// Several sends in one command: each card asks for its own text, by its own id, and the two sends
/// of one variable to two chats stay one card.
#[test]
fn several_sends_in_one_command_keep_their_own_texts() {
    let command = "plan=$(python3 plan.py); ghostex agents send S1u:P2alb:G1a \"$plan\"; ghostex agents send S1u:P2alb:G2b \"$plan\"; note=$(python3 note.py); ghostex agents send S1u:P2alb:G1a \"$note\"";
    let receipt = |to: &str, id: &str| {
        format!(
            "{{\"ok\":true,\"status\":\"delivered\",\"to\":\"{to}\",\"sendRequestId\":\"{id}\"}}"
        )
    };
    let output = [
        receipt("S1u:P2alb:G1a", "r1"),
        receipt("S1u:P2alb:G2b", "r2"),
        receipt("S1u:P2alb:G1a", "r3"),
    ]
    .join("\n");
    let mut state = chat(call("c1", T0 + 1_000, command, Some(&output)));
    assert_eq!(cards(&state).len(), 2);
    let (request, sends) = asked(&mut state, T0 + 90_000).expect("a read");
    let mut asked: Vec<(&str, &str)> = sends
        .iter()
        .map(|send| {
            (
                send["sendRequestId"].as_str().unwrap(),
                send["to"].as_str().unwrap(),
            )
        })
        .collect();
    asked.sort();
    assert_eq!(
        asked,
        [
            ("r1", "S1u:P2alb:G1a"),
            ("r2", "S1u:P2alb:G2b"),
            ("r3", "S1u:P2alb:G1a")
        ]
    );
    // The two to one chat ran side by side, so their time alone could not tell them apart.
    assert!(sends
        .iter()
        .all(|send| { (send["nearestMs"] == 0) == (send["to"] == "S1u:P2alb:G1a") }));
    answer(
        &mut state,
        request,
        json!({
            "c1#0": { "text": "The plan." },
            "c1#1": { "text": "The plan." },
            "c1#2": { "text": "The note." },
        }),
    );
    let bodies: Vec<_> = cards(&state)
        .iter()
        .map(|card| card["body"].clone())
        .collect();
    assert_eq!(bodies, ["The plan.", "The note."]);
}

/// `tail` cut the first receipt off: the one left belongs to the chat it names.
#[test]
fn a_receipt_left_by_tail_goes_to_the_send_it_names() {
    let command = "ghostex agents send S1u:P2alb:G1a \"$(python3 a.py)\"; ghostex agents send S1u:P2alb:G2b \"$(python3 b.py)\" | tail -1";
    let output =
        "{\"ok\":true,\"status\":\"delivered\",\"to\":\"S1u:P2alb:G2b\",\"sendRequestId\":\"r2\"}";
    let mut state = chat(call("c1", T0 + 1_000, command, Some(output)));
    let (_, sends) = asked(&mut state, T0 + 90_000).expect("a read");
    let of = |to: &str| sends.iter().find(|send| send["to"] == to).unwrap();
    assert_eq!(of("S1u:P2alb:G2b")["sendRequestId"], "r2");
    assert_eq!(of("S1u:P2alb:G1a")["sendRequestId"], "");
    assert_eq!(of("S1u:P2alb:G1a")["status"], "");
}

/// A file another command added to is known only in part, so the real text replaces what the
/// command shows once gxserver has it.
#[test]
fn a_partly_shown_text_is_replaced_by_the_real_one() {
    let command = "cat > /tmp/m.md <<'EOF'\nFirst part.\nEOF\ncat rules.md >> /tmp/m.md\nghostex agents send S1u:P2alb:G8free --body-file /tmp/m.md";
    let output =
        "{\"ok\":true,\"status\":\"delivered\",\"to\":\"S1u:P2alb:G8free\",\"sendRequestId\":\"r1\"}";
    let mut state = chat(call("c1", T0 + 1_000, command, Some(output)));
    assert_eq!(body(&state), "First part.");
    let (request, _) = asked(&mut state, T0 + 90_000).expect("a read");
    answer(
        &mut state,
        request,
        json!({ "c1#0": { "text": "First part.\n\nAnd the rules." } }),
    );
    assert_eq!(body(&state), "First part.\n\nAnd the rules.");
}

/// A queued message is asked about again once the watch says it arrived.
#[test]
fn a_queued_message_shows_its_text_once_it_arrived() {
    let command = "ghostex agents send S1u:P2alb:G8free --queue \"$(python3 a.py)\"";
    let output =
        "{\"ok\":true,\"status\":\"queued\",\"to\":\"S1u:P2alb:G8free\",\"sendRequestId\":\"r1\"}";
    let mut state = chat(call("c1", T0 + 1_000, command, Some(output)));
    let (request, _) = asked(&mut state, T0 + 90_000).expect("a read");
    answer(
        &mut state,
        request,
        json!({ "c1#0": { "state": "waiting" } }),
    );
    assert!(asked(&mut state, T0 + 91_000).is_none());
    state.session.agent_message_deliveries =
        Some(json!({ "r1": { "state": "delivered" }, "@sends": [] }));
    rows::refresh(&mut state, &context(T0 + 92_000));
    let (request, _) = asked(&mut state, T0 + 92_000).expect("asked again");
    answer(&mut state, request, json!({ "c1#0": { "text": "Go." } }));
    assert_eq!(body(&state), "Go.");
}

/// Broadcast mode hides private words in a text gxserver read back like in any other.
#[test]
fn broadcast_mode_masks_a_text_that_was_read_back() {
    let mut state = chat(call("c1", T0 + 1_000, START, Some(STARTED)));
    state.core.screenshot_mode = true;
    rows::refresh(&mut state, &context(T0 + 90_000));
    let (request, _) = asked(&mut state, T0 + 90_000).expect("a read");
    // Long enough to fold, so the card has a preview too.
    let text = format!(
        "Write to jane.roe@example.com with key sk-ant-api03-AbCdEf0123456789AbCdEf0123456789.{}",
        "\n\nAnd one more line of the brief.".repeat(40)
    );
    answer(&mut state, request, json!({ "c1#0": { "text": text } }));
    let card = cards(&state).remove(0);
    for shown in [
        card["body"].to_string(),
        card["markdown"].to_string(),
        card["card"]["preview"].to_string(),
    ] {
        assert!(shown.contains("Write to"), "{shown}");
        assert!(
            !shown.contains("jane.roe") && !shown.contains("AbCdEf0123"),
            "{shown}"
        );
    }
    let real = card["card"]["realPreview"].as_str().unwrap();
    assert!(real.contains("jane.roe@example.com"), "{real}");
    // Drawn again with nothing new, the card stays as it was; with the mode off it is the text.
    rows::refresh(&mut state, &context(T0 + 91_000));
    assert_eq!(cards(&state).remove(0), card);
    state.core.screenshot_mode = false;
    rows::refresh(&mut state, &context(T0 + 92_000));
    assert_eq!(body(&state), text);
}

/// A text only one of the chats could give is not shown as the other one's.
#[test]
fn a_text_one_chat_could_not_give_is_not_borrowed_from_another() {
    let command = "read -r msg < /tmp/first; ghostex agents send S1u:P2alb:G1a \"$msg\"; read -r msg < /tmp/second; ghostex agents send S2v:P3def:G2b \"$msg\"";
    let output = "{\"ok\":true,\"status\":\"delivered\",\"to\":\"S1u:P2alb:G1a\",\"sendRequestId\":\"r1\"}\n{\"ok\":true,\"status\":\"delivered\",\"to\":\"S2v:P3def:G2b\",\"sendRequestId\":\"r2\"}";
    let mut state = chat(call("c1", T0 + 1_000, command, Some(output)));
    let (request, _) = asked(&mut state, T0 + 90_000).expect("a read");
    answer(
        &mut state,
        request,
        json!({ "c1#0": { "text": "For the first." }, "c1#1": { "state": "offline" } }),
    );
    let shown: Vec<String> = cards(&state)
        .iter()
        .map(|card| card["body"].as_str().unwrap().to_string())
        .collect();
    let shown = shown.join("\n");
    assert_eq!(shown.matches("For the first.").count(), 1, "{shown}");
    assert!(shown.contains("isn't connected"), "{shown}");
}

/// The same where the command shows most of the text: each chat has its own words.
#[test]
fn a_partly_shown_text_known_for_one_chat_is_shown_as_that_chats() {
    let command = "msg=\"Go to $(hostname).\"; ghostex agents send S1u:P2alb:G1a \"$msg\"; ghostex agents send S2v:P3def:G2b \"$msg\"";
    let output = "{\"ok\":true,\"status\":\"delivered\",\"to\":\"S1u:P2alb:G1a\",\"sendRequestId\":\"r1\"}\n{\"ok\":true,\"status\":\"delivered\",\"to\":\"S2v:P3def:G2b\",\"sendRequestId\":\"r2\"}";
    let mut state = chat(call("c1", T0 + 1_000, command, Some(output)));
    let (request, _) = asked(&mut state, T0 + 90_000).expect("a read");
    answer(
        &mut state,
        request,
        json!({ "c1#0": { "text": "Go to m7." }, "c1#1": { "state": "offline" } }),
    );
    let shown: Vec<String> = cards(&state)
        .iter()
        .map(|card| card["body"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(shown.len(), 1);
    let shown = shown.join("\n");
    assert_eq!(shown.matches("Go to m7.").count(), 1, "{shown}");
    assert!(shown.contains("isn't connected"), "{shown}");
}

/// Two sends to one chat, one after the other: gxserver hears how close they ran.
#[test]
fn a_send_says_how_close_another_one_to_that_chat_ran() {
    let command = "ghostex agents send S1u:P2alb:G1a \"$(python3 a.py)\"";
    let mut calls = call("c1", T0 + 1_000, command, Some("{\"ok\":true"));
    calls.extend(call("c2", T0 + 4_500, command, Some("{\"ok\":true")));
    let mut state = chat(calls);
    let (_, sends) = asked(&mut state, T0 + 90_000).expect("a read");
    assert_eq!(sends.len(), 2);
    // The first answered 2 seconds after its call.
    assert!(sends.iter().all(|send| send["nearestMs"] == 1_500));
}
