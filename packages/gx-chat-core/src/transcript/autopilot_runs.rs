//! What Autopilot did in this chat (gxserver's `autopilot.actions`, from its log), placed in the
//! transcript by time, one card for each run of actions with no transcript row between them. The
//! card is a title with the time and one line under it: for one action what it did and why
//! ("Autopilot sent "carry on"" / "It stopped mid-task."), for several how many and what each did.
//! Only a run of several opens, to a row each with its own time. autopilot_words.rs has the words.
//!
//! CDXC:Autopilot 2026-12-26 DECISION:
//! User, of a row that opened to its own text again ("why duplicate text here"), picked version C on the page "Autopilot row without the repeats" (Q2926): the reason always stands under the title, one action has nothing to open, and several open to one short line each. Then: "I want it to be 'Turn off,' and when you click on it, it says 'This chat' or 'Always,' ... Also, we need to add 'Configure' under there, under a separator line." So the row has one button, "Turn off", whose menu is This chat, Always, a line, Configure (autopilot_switch.rs). Supersedes the 2026-12-05 card (Q526 C) that opened to what was asked, the answer and why, with "Turn off for this chat" and "Open Autopilot log". Kept from it: one card for a run of actions, no Undo, and "decline needs a block icon instead of the plane icon": what Autopilot declined or left for the user wears a block, what it did the plane. On the phone the menu opens on a hold.

use ghostex_gx_protocol::{ChatBlock, ChatMessage, ChatRole, ChatSource, CustomMessage};
use serde_json::{json, Value};

use crate::extras::autopilot_card::AutopilotAction;
use crate::extras::autopilot_switch::Switch;
use crate::state::ChatRow;
use crate::transcript::autopilot_words;

/// The `customType` of a run's row.
pub const AUTOPILOT_RUN_CUSTOM_TYPE: &str = "ghostex-autopilot";
const AUTOPILOT_RUN_ID_PREFIX: &str = "autopilot-run:";

/// `transcript` with a row for each run of `actions` (oldest first), placed by time. Actions older
/// than the first row shown belong to history that is not loaded, so they are left out.
pub fn with_autopilot_rows(
    transcript: Vec<ChatRow>,
    actions: &[AutopilotAction],
    switch: Switch,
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
                out.push(run_row(&run, switch, next.peek().is_none()));
            }
        }
        out.push(row);
    }
    let rest: Vec<AutopilotAction> = next.cloned().collect();
    if !rest.is_empty() {
        out.push(run_row(&rest, switch, true));
    }
    out
}

/// `newest`: the chat's last such row, whose button always shows.
fn run_row(run: &[AutopilotAction], switch: Switch, newest: bool) -> ChatRow {
    let first = &run[0];
    let said: Vec<_> = run.iter().map(autopilot_words::words).collect();
    let title = autopilot_words::run_title(&said);
    let words = autopilot_words::rows(&said);
    let reasons: Vec<String> = words.iter().map(autopilot_words::under).collect();
    // The same reason for every action is said once, under them.
    let shared = (run.len() > 1 && reasons.iter().all(|reason| *reason == reasons[0]))
        .then(|| reasons[0].clone())
        .filter(|reason| !reason.is_empty());
    let rows: Vec<Value> = run
        .iter()
        .zip(&words)
        .zip(&reasons)
        .map(|((action, words), reason)| {
            json!({
                "id": action.id,
                "atMs": action.at_ms,
                "icon": action.icon,
                "title": words.title,
                "fullTitle": autopilot_words::full_title(words),
                "why": if shared.is_some() { "" } else { reason },
            })
        })
        .collect();
    let under = match reasons.as_slice() {
        [one] => one.clone(),
        _ => autopilot_words::list_line(&words),
    };
    std::sync::Arc::new(ChatMessage {
        id: format!("{AUTOPILOT_RUN_ID_PREFIX}{}", first.id),
        role: ChatRole::System,
        blocks: vec![ChatBlock::Text {
            text: title.clone(),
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
                "title": title,
                "under": under,
                "rows": rows,
                "sharedWhy": shared,
                "button": switch.button(),
                "newest": newest,
                "actionsTitle": switch.menu_title(),
                "actions": switch.menu(),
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
        "under": details["under"],
        "rows": details["rows"],
        "sharedWhy": details["sharedWhy"],
        "button": details["button"],
        "newest": details["newest"],
        "actionsTitle": details["actionsTitle"],
        "actions": details["actions"],
        "lastAtMs": details["lastAtMs"],
    }))
}
