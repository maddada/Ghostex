//! The "Autopilot did 3 things" card: what Autopilot did in this chat (gxserver's
//! `autopilot.actions`, from its log) placed in the transcript by time, one card for each run of
//! actions with no transcript row between them. Folded it is one line: the action's own sentence
//! when there is one ("Autopilot approved rm -rf build/"), else "Autopilot did 3 things", with the
//! time. Open, it has a row each: what was asked, the answer and why, a plane for what it did and
//! a block for what it declined or left for the user; then "Turn off for this chat" and "Open
//! Autopilot log".
//!
//! CDXC:Autopilot 2026-12-05 DECISION:
//! User, round 2 Autopilot page (Q526 C): one card for a run of actions ("Autopilot did 3 things"), opening to a row each with what was asked, the answer and why (from Autopilot's log), plus "Turn off for this chat" and "Open Autopilot log", and no Undo. "decline needs a block icon instead of the plane icon": a row where Autopilot declined or left it for the user wears a block icon; rows it did wear the plane. gxserver keeps the actions in Autopilot's log, so the card survives a reload. On the phone the card opens on a tap and its two actions sit in the long-press menu.

use ghostex_gx_protocol::{ChatBlock, ChatMessage, ChatRole, ChatSource, CustomMessage};
use serde_json::{json, Value};

use crate::extras::autopilot_card::AutopilotAction;
use crate::state::ChatRow;

/// The `customType` of a run's row.
pub const AUTOPILOT_RUN_CUSTOM_TYPE: &str = "ghostex-autopilot";
const AUTOPILOT_RUN_ID_PREFIX: &str = "autopilot-run:";

/// `transcript` with a row for each run of `actions` (oldest first), placed by time. Actions older
/// than the first row shown belong to history that is not loaded, so they are left out.
pub fn with_autopilot_rows(
    transcript: Vec<ChatRow>,
    actions: &[AutopilotAction],
    turn_off: bool,
) -> Vec<ChatRow> {
    if actions.is_empty() {
        return transcript;
    }
    let Some(first_at) = transcript.iter().find_map(|row| row.timestamp) else {
        return transcript;
    };
    let mut next = actions
        .iter()
        .filter(|action| action.at_ms >= first_at)
        .peekable();
    if next.peek().is_none() {
        return transcript;
    }
    let mut out = Vec::with_capacity(transcript.len() + 1);
    for row in transcript {
        if let Some(time) = row.timestamp {
            let mut run = Vec::new();
            while let Some(action) = next.next_if(|action| action.at_ms < time) {
                run.push(action.clone());
            }
            if !run.is_empty() {
                out.push(run_row(&run, turn_off));
            }
        }
        out.push(row);
    }
    let rest: Vec<AutopilotAction> = next.cloned().collect();
    if !rest.is_empty() {
        out.push(run_row(&rest, turn_off));
    }
    out
}

/// "Autopilot approved rm -rf build/" from the row title "Approved rm -rf build/".
fn sentence(title: &str) -> String {
    let mut chars = title.chars();
    match chars.next() {
        Some(first) => format!("Autopilot {}{}", first.to_lowercase(), chars.as_str()),
        None => "Autopilot did something".to_string(),
    }
}

fn run_title(run: &[AutopilotAction]) -> String {
    match run {
        [one] => sentence(&one.title),
        _ => format!("Autopilot did {} things", run.len()),
    }
}

fn run_row(run: &[AutopilotAction], turn_off: bool) -> ChatRow {
    let first = &run[0];
    let rows: Vec<Value> = run
        .iter()
        .map(|action| {
            json!({
                "id": action.id,
                "atMs": action.at_ms,
                "icon": action.icon,
                "title": action.title,
                "asked": action.asked,
                "answer": action.answer,
                "why": action.why,
            })
        })
        .collect();
    let mut actions = Vec::new();
    if turn_off {
        actions.push(json!({
            "id": "turnOff",
            "label": "Turn off for this chat",
            "icon": "plane",
            "command": { "type": "toggleAutopilot" },
        }));
    }
    actions.push(json!({
        "id": "openLog",
        "label": "Open Autopilot log",
        "icon": "settings",
        "command": { "type": crate::extras::autopilot::OPEN_SETTINGS_COMMAND },
    }));
    std::sync::Arc::new(ChatMessage {
        id: format!("{AUTOPILOT_RUN_ID_PREFIX}{}", first.id),
        role: ChatRole::System,
        blocks: vec![ChatBlock::Text {
            text: run_title(run),
        }],
        async_questions: None,
        timestamp: Some(first.at_ms),
        source: ChatSource::Transcript,
        turn_id: None,
        byte_offset: None,
        queued: false,
        deferred_work: None,
        startup_delivery: None,
        api_error: None,
        mention_paths: None,
        custom_message: Some(CustomMessage {
            custom_type: AUTOPILOT_RUN_CUSTOM_TYPE.to_string(),
            details: Some(json!({
                "title": run_title(run),
                "rows": rows,
                "actions": actions,
                "lastAtMs": run.last().map_or(first.at_ms, |action| action.at_ms),
            })),
        }),
        message_number: None,
        message_ref: None,
        held_notes: None,
        user_wrote: false,
        compaction: None,
    })
}

/// A run's row. It stays in view where it happened instead of folding into the turn's work
/// (`turns::partition_completed_work`): Autopilot answers cards while a turn runs, and a card folded
/// under "Worked for 1m" would hide what it did.
pub fn is_autopilot_run_row(message: &ChatMessage) -> bool {
    message.id.starts_with(AUTOPILOT_RUN_ID_PREFIX)
        && message
            .custom_message
            .as_ref()
            .is_some_and(|custom| custom.custom_type == AUTOPILOT_RUN_CUSTOM_TYPE)
}

/// The `autopilot-run` system card of a run's row (times are added by the projection, which knows
/// the clock), or nothing for any other row. `text` keeps the one line for a renderer that does
/// not know the kind.
pub fn autopilot_run_card(message: &ChatMessage) -> Option<Value> {
    if !message.id.starts_with(AUTOPILOT_RUN_ID_PREFIX) {
        return None;
    }
    let custom = message.custom_message.as_ref()?;
    if custom.custom_type != AUTOPILOT_RUN_CUSTOM_TYPE {
        return None;
    }
    let details = custom.details.as_ref()?;
    Some(json!({
        "kind": "autopilot-run",
        "title": details["title"],
        "text": details["title"],
        "rows": details["rows"],
        "actions": details["actions"],
        "lastAtMs": details["lastAtMs"],
    }))
}
