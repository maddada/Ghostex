//! A slash command and what it printed, for every shape an agent records them in: the command is
//! the user's own bubble (in monospace) and its output a status note under it.
//!
//! The shapes: Claude Code's own `<command-name>` / `<local-command-stdout>` records; gxserver's
//! archived rows (`local-command:<id>`), which are how every other agent (Codex, OpenCode, Pi,
//! Hermes, Empryo, Cursor and the rest, none of which records a slash command itself) gets its
//! commands into the chat; and the live acknowledgement (`app-command-local:<id>`) before the
//! archive takes over.

use ghostex_gx_chat_core::protocol::ChatMessage;
use ghostex_gx_chat_core::session::app_commands::{app_commands_as_messages, local_command_texts};
use ghostex_gx_chat_core::session::composition::surface_skill_invocation_user_turns;
use ghostex_gx_chat_core::transcript::line_breaks::AgentLineBreaks;
use ghostex_gx_chat_core::transcript::noise::is_hidden_message;
use ghostex_gx_chat_core::transcript::presentation::project_message;
use ghostex_gx_chat_core::transcript::turns::opens_turn;
use ghostex_gx_chat_core::ChatContext;
use serde_json::{json, Value};
use std::cell::OnceCell;
use std::collections::HashMap;

/// The rows as the core holds them (`ChatRow`).
fn shared(rows: &[ChatMessage]) -> Vec<ghostex_gx_chat_core::state::ChatRow> {
    rows.iter().cloned().map(std::sync::Arc::new).collect()
}

fn user_row(id: &str, text: &str) -> ChatMessage {
    serde_json::from_value(json!({
        "id": id,
        "role": "user",
        "blocks": [{ "type": "text", "text": text }],
        "timestamp": 1_700_000_000_000_i64,
        "source": "transcript",
    }))
    .unwrap()
}

fn projected(message: &ChatMessage) -> Value {
    project_message(
        message,
        &OnceCell::new(),
        &[std::sync::Arc::new((message).clone())],
        "claude",
        None,
        AgentLineBreaks::default(),
        &ChatContext::default(),
        &HashMap::new(),
        &[],
        false,
        false,
        false,
    )
}

fn surfaced(rows: &[ChatMessage]) -> Vec<Value> {
    surfaced_rows(&shared(rows))
}

fn surfaced_rows(rows: &[ghostex_gx_chat_core::state::ChatRow]) -> Vec<Value> {
    surface_skill_invocation_user_turns(rows)
        .iter()
        .map(|row| projected(row))
        .collect()
}

/// The command row as the user's bubble: plain text, monospace, a turn of its own.
fn assert_bubble(row: &Value, text: &str) {
    assert!(row["suppressed"].is_null(), "a bubble, not a marker: {row}");
    assert_eq!(row["copyText"], text);
    assert_eq!(row["slashCommand"], true);
}

#[test]
fn claude_rename_is_a_bubble_then_a_note() {
    let rows = surfaced(&[
        user_row(
            "c1",
            "<command-message>rename</command-message>\n<command-name>/rename</command-name>\n<command-args>Agent status tracking via hooks</command-args>",
        ),
        user_row(
            "c2",
            "<local-command-stdout>Session renamed to: Agent status tracking via hooks</local-command-stdout>",
        ),
    ]);
    assert_bubble(&rows[0], "/rename Agent status tracking via hooks");
    let note = &rows[1]["suppressed"];
    assert_eq!(note["kind"], "status");
    assert_eq!(note["subject"], "command");
    assert_eq!(note["tone"], "neutral");
    assert_eq!(
        note["label"],
        "Session renamed to: Agent status tracking via hooks"
    );
    assert_eq!(note["expandable"], false);
    assert_eq!(rows[1]["slashCommand"], false);
}

#[test]
fn claude_built_in_without_output_is_only_the_bubble() {
    let rows = surfaced(&[user_row("c1", "<command-name>/clear</command-name>")]);
    assert_eq!(rows.len(), 1);
    assert_bubble(&rows[0], "/clear");
}

#[test]
fn claude_plugin_skill_keeps_the_name_the_user_typed() {
    let rows = surfaced(&[user_row(
        "c1",
        "<command-message>review</command-message>\n<command-name>/toolkit:review</command-name>\n<command-args>the parser</command-args>",
    )]);
    assert_bubble(&rows[0], "/review the parser");
}

#[test]
fn multi_line_output_shows_its_first_line_and_opens_to_the_rest() {
    let rows = surfaced(&[user_row(
        "c2",
        "<local-command-stdout>\u{1b}[1mCurrent session\u{1b}[22m\n5h 12% used\n7d 40% used</local-command-stdout>",
    )]);
    let note = &rows[0]["suppressed"];
    assert_eq!(note["kind"], "status");
    assert_eq!(note["label"], "Current session");
    assert_eq!(note["expandable"], true);
    assert_eq!(note["text"], "Current session\n5h 12% used\n7d 40% used");
}

#[test]
fn stderr_output_is_an_error_note() {
    let rows = surfaced(&[user_row(
        "c2",
        "<local-command-stderr>Unknown skill: nope</local-command-stderr>",
    )]);
    assert_eq!(rows[0]["suppressed"]["tone"], "error");
    assert_eq!(rows[0]["suppressed"]["label"], "Unknown skill: nope");
}

/// Codex, OpenCode, Pi, Hermes, Empryo and Cursor record no slash command themselves: gxserver
/// archives the ones sent from chat and replays them as these escaped rows on every read.
#[test]
fn archived_command_for_any_agent_is_a_bubble_then_a_note() {
    let texts = local_command_texts("/status", Some("Model: gpt-6\nDirectory: ~/dev <main>"));
    let rows = surfaced(&[
        user_row("local-command:a1", &texts[0]),
        user_row("local-command:a1:output", &texts[1]),
    ]);
    assert_bubble(&rows[0], "/status");
    let note = &rows[1]["suppressed"];
    assert_eq!(note["kind"], "status");
    assert_eq!(note["label"], "Model: gpt-6");
    assert_eq!(note["text"], "Model: gpt-6\nDirectory: ~/dev <main>");
    assert_eq!(note["expandable"], true);
}

#[test]
fn archived_command_with_arguments_keeps_them() {
    let texts = local_command_texts("/goal ship <the> parser", None);
    assert_eq!(texts.len(), 1);
    let rows = surfaced(&[user_row("local-command:a2", &texts[0])]);
    assert_bubble(&rows[0], "/goal ship <the> parser");
}

/// The live acknowledgement of a command sent from chat, before the archive replays it.
#[test]
fn live_command_sent_from_chat_is_a_bubble_then_a_note() {
    let live = app_commands_as_messages(
        &[json!({
            "id": "k1",
            "command": "/rename Fix parser",
            "localCommand": true,
            "output": "Session renamed to: Fix parser",
            "sentAt": "2026-11-02T10:00:00.000Z",
        })],
        &[],
    );
    let rows = surfaced_rows(&live);
    assert_eq!(rows.len(), 2);
    assert_bubble(&rows[0], "/rename Fix parser");
    assert_eq!(rows[1]["suppressed"]["kind"], "status");
    assert_eq!(
        rows[1]["suppressed"]["label"],
        "Session renamed to: Fix parser"
    );
}

/// The model, effort and Fast mode controls type their commands; the result row is the record.
#[test]
fn model_command_stays_hidden_behind_its_result() {
    let rows = surface_skill_invocation_user_turns(&shared(&[
        user_row(
            "c1",
            "<command-name>/model</command-name>\n<command-args>sonnet</command-args>",
        ),
        user_row(
            "c2",
            "<local-command-stdout>Set model to Sonnet 5.5 for this session only</local-command-stdout>",
        ),
    ]));
    let projected: Vec<Value> = rows.iter().map(|row| projected(row)).collect();
    assert!(is_hidden_message(&rows[0]));
    assert_eq!(
        projected[1]["suppressed"]["label"],
        "Set model to Sonnet 5.5"
    );
    assert_eq!(projected[1]["suppressed"]["subject"], "setting");
}

/// Claude Code 2.1.353 answers a typed `/model <id>` with a bare "Set model to `<id>`": the row is
/// the model's name with no backticks, and an unknown newer id keeps its own name.
#[test]
fn a_typed_model_id_reads_as_the_model_name() {
    for (output, label) in [
        ("Set model to `claude-opus-5-6`", "Set model to Opus 5.6"),
        (
            "Set model to `claude-sonnet-5-6`",
            "Set model to Sonnet 5.6",
        ),
        (
            "Set model to `claude-opus-5-7[1m]`",
            "Set model to Opus 5.7",
        ),
        ("Set model to `opus[1m]`", "Set model to opus[1m]"),
    ] {
        let rows = surface_skill_invocation_user_turns(&shared(&[
            user_row(
                "c1",
                "<command-name>/model</command-name>\n<command-args>claude-opus-5-6</command-args>",
            ),
            user_row(
                "c2",
                &format!("<local-command-stdout>{output}</local-command-stdout>"),
            ),
        ]));
        let projected: Vec<Value> = rows.iter().map(|row| projected(row)).collect();
        assert!(is_hidden_message(&rows[0]));
        assert_eq!(projected[1]["suppressed"]["label"], label, "{output}");
        assert_eq!(projected[1]["suppressed"]["subject"], "setting");
    }
}

/// Claude Code 2.1.354 answers `/model <alias>` with `alias (full-id)`: the row names the model
/// Claude confirmed, as the chat box names it, so an older Claude Code's Sonnet 5.5 says 5.5.
#[test]
fn an_alias_reply_reads_as_the_model_claude_confirmed() {
    for (output, label) in [
        (
            "Set model to `opus[1m] (claude-opus-5-6)`",
            "Set model to Opus 5.6",
        ),
        (
            "Set model to `opus (claude-opus-5-6)`",
            "Set model to Opus 5.6",
        ),
        (
            "Set model to `sonnet (claude-sonnet-5-5)`",
            "Set model to Sonnet 5.5",
        ),
        (
            "Set model to `opus[1m] (claude-opus-5-5)` for this session only",
            "Set model to Opus 5.5",
        ),
        (
            "Set model to `sonnet (claude-sonnet-5-6)` with low effort",
            "Set model to Sonnet 5.6 with Low effort",
        ),
        (
            "Set model to `Opus 5.6 (1M context)`",
            "Set model to Opus 5.6",
        ),
        ("Set model to `Default (Opus 5.6)`", "Set model to Opus 5.6"),
        (
            "Set model to `Default (Opus 5.6 (1M context))`",
            "Set model to Opus 5.6",
        ),
        // A model the chat cannot name keeps Claude's own words.
        (
            "Set model to `opus[1m] (some-new-model)`",
            "Set model to opus[1m] (some-new-model)",
        ),
        (
            "Set model to `Opus 5.5` and saved as your default for new sessions",
            "Set model to Opus 5.5",
        ),
    ] {
        let rows = surface_skill_invocation_user_turns(&shared(&[
            user_row(
                "c1",
                "<command-name>/model</command-name>\n<command-args>opus[1m]</command-args>",
            ),
            user_row(
                "c2",
                &format!("<local-command-stdout>{output}</local-command-stdout>"),
            ),
        ]));
        let projected: Vec<Value> = rows.iter().map(|row| projected(row)).collect();
        assert_eq!(projected[1]["suppressed"]["label"], label, "{output}");
        assert_eq!(projected[1]["suppressed"]["subject"], "setting");
    }
}

/// Empryo's model row (gxserver writes it from the model id) names the model as its chat box does.
#[test]
fn an_empryo_model_row_reads_as_the_chat_box_names_the_model() {
    for (text, label) in [
        (
            "Set model to gpt-6.1-sol with high effort",
            "Set model to 6.1 Sol with High effort",
        ),
        ("Set model to claude-opus-5-6", "Set model to Opus 5.6"),
        ("Set model to glm-5.3", "Set model to glm-5.3"),
    ] {
        let row: ChatMessage = serde_json::from_value(json!({
            "id": "empryo:note:t:0",
            "role": "system",
            "blocks": [{ "type": "text", "text": text }],
            "timestamp": 1_700_000_000_000_i64,
            "source": "transcript",
        }))
        .unwrap();
        assert_eq!(projected(&row)["suppressed"]["label"], label, "{text}");
    }
}

/// The same name for the model the chat box's pill shows.
#[test]
fn the_row_and_the_chat_box_share_one_name() {
    use ghostex_gx_chat_core::menus::catalog::chat_model_name;
    use ghostex_gx_chat_core::transcript::noise::shown_model_name;
    for id in [
        "claude-opus-5-6",
        "claude-fable-5-2",
        "gpt-6.2-sol",
        "Opus 5.6",
    ] {
        assert_eq!(shown_model_name(id), chat_model_name(id), "{id}");
    }
}

/// A slash command opens its own turn, so it keeps its scroll mark; its output opens none.
#[test]
fn the_command_opens_a_turn_and_its_output_does_not() {
    let rows = surface_skill_invocation_user_turns(&shared(&[
        user_row(
            "c1",
            "<command-name>/rename</command-name>\n<command-args>X</command-args>",
        ),
        user_row(
            "c2",
            "<local-command-stdout>Session renamed to: X</local-command-stdout>",
        ),
    ]));
    assert!(opens_turn(&rows[0]));
    assert!(!opens_turn(&rows[1]));
}

#[test]
fn a_path_or_a_sentence_is_not_a_slash_command() {
    for text in [
        "/Users/me/notes.md is broken",
        "please run /review",
        "/review\nand then the tests",
    ] {
        assert_eq!(
            projected(&user_row("u1", text))["slashCommand"],
            false,
            "{text}"
        );
    }
    assert_eq!(
        projected(&user_row("u1", "/review the parser"))["slashCommand"],
        true
    );
}
