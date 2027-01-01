//! A compaction nobody typed: what its row says, its ⋯ menu, and turning it off from there.
//!
//! CDXC:SessionChat 2026-12-23 DECISION:
//! User, about a chat Ghostex had compacted while it sat idle: "We didn't indicate this to the user in any way, so he doesn't know why we sent a compact automatically for him. We need to make it clear in the setting. Somehow, we need three dots. He clicks on them, and he can disable this if he wants. We clear text about what happened. I don't like that we just show /compact. That's not correct." So a compaction Ghostex or the agent started never shows as a `/compact` the user typed: one quiet row says what happened, how much smaller the chat got and why, and its ⋯ menu turns that kind of compaction off (with Undo) or opens its setting. A `/compact` the user typed or pressed stays theirs. One that nothing recorded says only "Chat compacted".
//!
//! gxserver knows who asked (`server/src/chat_compactions.rs`): it puts `reason` and `setting` on the
//! compaction's rows. A row without a reason is the user's own, or comes from an older gxserver, and
//! keeps the look it always had.
//! SEE-ALSO: server/src/chat_compactions.rs (the reasons), apps/desktop/src/app/native_chat/compaction_row.rs
//! and apps/mobile/app/src/chat/native/transcript/CompactionRow.tsx (the drawing).

use ghostex_gx_protocol::{ChatMessage, ChatRole, ChatSource, CompactionSwitch};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Arc;

use crate::action::UserAction;
use crate::effect::Effect;
use crate::state::{ChatRow, ChatState};
use crate::wire::{ChatRpcMethod, RpcOutcome};

/// The settings a row can turn off, by their settings key.
pub const CLAUDE_IDLE: &str = "claudeIdleCompaction";
pub const ANTIGRAVITY_IDLE: &str = "antigravityIdleCompaction";
pub const OPENCODE_IDLE: &str = "opencodeIdleCompaction";
pub const GROK_IDLE: &str = "grokIdleCompaction";
pub const WORKERS: &str = "compactWorkersBeforeReturn";
pub const OFFER: &str = "offerCompactBeforeSending";
pub const QUICK: &str = "backgroundCompactionEnabled";

/// Every setting above: what a read carries and what gxserver lets a row change.
pub const SWITCHES: [&str; 7] = [
    CLAUDE_IDLE,
    ANTIGRAVITY_IDLE,
    OPENCODE_IDLE,
    GROK_IDLE,
    WORKERS,
    OFFER,
    QUICK,
];

/// The reason of a compaction whose sender nothing recorded.
pub const UNKNOWN: &str = "unknown";
/// The reason of the compact card's countdown running out (`composer/compact_prompt.rs`).
pub const BEFORE_SENDING: &str = "beforeSending";

/// Which part of a compaction a transcript row is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompactionRow {
    /// The `/compact` that asked for it.
    Command,
    /// The agent's record that it happened.
    Record,
    /// Claude Code's own "Compacted while idle" line, under its record.
    IdleNotice,
}

/// What `message` is of a compaction, as gxserver sends it or as the chat holds it.
pub fn compaction_row(message: &ChatMessage) -> Option<CompactionRow> {
    if message.source != ChatSource::Transcript || message.queued {
        return None;
    }
    match message.role {
        ChatRole::User => crate::transcript::noise::is_compact_command_row(message)
            .then_some(CompactionRow::Command),
        ChatRole::System => {
            if crate::transcript::noise::is_idle_compaction_notice(message) {
                Some(CompactionRow::IdleNotice)
            } else {
                crate::transcript::noise::is_compaction_record(message)
                    .then_some(CompactionRow::Record)
            }
        }
        _ => None,
    }
}

fn reason_of(message: &ChatMessage) -> Option<&str> {
    message.compaction.as_ref()?.reason.as_deref()
}

/// Takes the `/compact` of a compaction the user did not ask for out of the chat, handing its
/// reason to the record under it. Runs on folded rows, where a command sits right above its record
/// (`noise::fold_compaction_pairs`).
pub fn hide_automatic_commands(rows: Vec<ChatRow>) -> Vec<ChatRow> {
    if !rows.iter().any(|row| reason_of(row).is_some()) {
        return rows;
    }
    let mut kept: Vec<ChatRow> = Vec::with_capacity(rows.len());
    let mut rows = rows.into_iter().peekable();
    while let Some(row) = rows.next() {
        if compaction_row(&row) != Some(CompactionRow::Command) {
            kept.push(row);
            continue;
        }
        let record = rows
            .peek_mut()
            .filter(|next| compaction_row(next) == Some(CompactionRow::Record));
        let own = row.compaction.as_ref();
        match record {
            Some(record) => {
                if reason_of(record).is_none() {
                    if let Some(own) = own.filter(|own| own.reason.is_some()) {
                        let info = Arc::make_mut(record)
                            .compaction
                            .get_or_insert_with(Default::default);
                        info.reason = own.reason.clone();
                        info.setting = own.setting.clone();
                        info.switch = own.switch.clone();
                    }
                }
                if reason_of(record).is_none() {
                    kept.push(row);
                }
            }
            // Still compacting (the live strip says so), or refused: nothing to show either way.
            None if own.is_some_and(|own| own.reason.is_some()) => {}
            None => kept.push(row),
        }
    }
    kept
}

/// The agent whose cache `setting` is about.
fn agent_name(setting: &str) -> &'static str {
    match setting {
        ANTIGRAVITY_IDLE => "Antigravity",
        OPENCODE_IDLE => "OpenCode",
        GROK_IDLE => "Grok Build",
        _ => "Claude",
    }
}

/// What the row says happened, and why. `by`: the chat's agent, when it is known.
///
/// CDXC:SessionChat 2026-12-24 DECISION:
/// User, of "Compacted automatically when full" on a 1M chat compacted at 370K: "everywhere we say "when full" it's not full yet tho so its wrong". Picked (Q2506): the line names who did it, and "you need to say that this is the "model recommended target tokens""; elsewhere (Q2509) "need to call it the "recommended compaction target" somehow". Quick Compact's line stays as it was (Q2507). So only a chat the agent refuses to go on with is called full.
fn words(reason: &str, setting: &str, by: Option<&str>) -> (String, String) {
    if reason == "full" {
        let by = by.unwrap_or("The agent");
        return (
            format!("{by} compacted this chat by itself"),
            "It reached the model's recommended compaction target.".into(),
        );
    }
    let agent = agent_name(setting);
    let (label, why) = match reason {
        UNKNOWN => ("Chat compacted", String::new()),
        "idle" => (
            "Compacted automatically while idle",
            format!("This keeps your next message cheaper: the chat was about to drop out of {agent}'s cache."),
        ),
        "coordinator" => (
            "Compacted automatically between tasks",
            "This coordinator had grown long, and a shorter one costs less with every message.".into(),
        ),
        "worker" => (
            "Compacted automatically before its coordinator's message",
            "This thread had sat idle long enough to drop out of the cache, so a shorter chat makes its next reply cheaper.".into(),
        ),
        BEFORE_SENDING => (
            "Compacted automatically before your message",
            "The countdown on the compact question ran out, so it ran the choice you made last time.".into(),
        ),
        "quick" => (
            "Compacted automatically by Quick Compact",
            "The chat was nearly full. Its summary was already written, so there was almost no wait.".into(),
        ),
        "restart" => (
            "Compacted automatically after a restart",
            "The chat was long and out of the cache, so carrying on this way costs less.".into(),
        ),
        "limit" => (
            "Compacted automatically after a usage limit",
            "The chat was long and out of the cache, so carrying on this way costs less.".into(),
        ),
        // The agent refused to go on (`server/src/accounts/refused_request.rs`): really full.
        "fullChat" => (
            "Compacted automatically because the chat was full",
            "The agent couldn't take another message until then.".into(),
        ),
        "autopilot" => (
            "Compacted automatically between checks",
            "Autopilot keeps its own chat short.".into(),
        ),
        // A reason a newer gxserver knows and this chat does not.
        _ => ("Compacted automatically", String::new()),
    };
    (label.to_string(), why)
}

/// What the row says once its setting was turned off or on from it.
fn changed_words(setting: &str, switch: &CompactionSwitch) -> String {
    let agent = agent_name(setting);
    match (setting, switch.on) {
        (_, true) => "Turned back on.".to_string(),
        (WORKERS, _) => {
            "Turned off. Threads are no longer compacted before their coordinator returns.".into()
        }
        (OFFER, _) => "Turned off. Ghostex no longer asks to compact before sending.".into(),
        (QUICK, _) => {
            "Turned off. Compacting takes longer again.".into()
        }
        _ if switch.later => format!(
            "Turned off for {agent} chats you start or reopen from now on. This one keeps it until you reopen it."
        ),
        // An open Terminal-based Claude compacts by itself, by what it was started with.
        (CLAUDE_IDLE, _) => "Turned off. Idle Claude chats are no longer compacted. Terminal-based ones follow when you reopen them.".into(),
        _ => format!("Turned off. Ghostex no longer compacts idle {agent} chats."),
    }
}

/// The Settings row `setting` is, by its title, for the page's search.
/// SEE-ALSO: packages/settings-catalog/src/pages/agents.rs (the titles).
fn setting_title(setting: &str) -> &'static str {
    match setting {
        WORKERS => "Compact workers before giving them more work",
        OFFER => "Offer to compact before sending",
        QUICK => "Quick Compact",
        ABOVE => "Compact chats above",
        ANTIGRAVITY_IDLE => "Compact idle Antigravity chats automatically",
        OPENCODE_IDLE => "Compact idle OpenCode chats automatically",
        GROK_IDLE => "Compact idle Grok Build chats automatically",
        _ => "Compact idle Claude chats automatically",
    }
}

/// The size carrying on after a break compacts at; a number, so it has nothing to turn off.
const ABOVE: &str = "claudeIdleCompactAbove";

fn turn_off_label(setting: &str) -> String {
    match setting {
        WORKERS => "Turn off for all threads".into(),
        OFFER => "Stop asking before sending".into(),
        QUICK => "Turn off Quick Compact".into(),
        _ => format!("Turn off for all {} chats", agent_name(setting)),
    }
}

fn switch_command(row: &str, setting: &str, on: bool) -> Value {
    json!({ "type": "setAutomaticCompaction", "id": row, "setting": setting, "on": on })
}

/// The row's ⋯ menu.
fn menu(row: &str, reason: &str, setting: &str, switch: Option<&CompactionSwitch>) -> Vec<Value> {
    let mut rows = Vec::new();
    if let Some(switch) = switch {
        rows.push(if switch.on {
            json!({
                "label": turn_off_label(setting),
                "iconPath": "titlebar/player-pause.svg",
                "command": switch_command(row, setting, false),
            })
        } else {
            json!({
                "label": "Turn back on",
                "iconPath": "titlebar/player-play.svg",
                "command": switch_command(row, setting, true),
            })
        });
    }
    let opened = match (setting, reason) {
        ("", "restart" | "limit") => ABOVE,
        // The agent's own: what Ghostex can do about it is Quick Compact.
        ("", _) => return rows,
        (setting, _) => setting,
    };
    rows.push(json!({
        "label": "Open this setting",
        "iconPath": "titlebar/settings.svg",
        "command": {
            "type": "openAgentSettings",
            "page": if opened == QUICK { "extensions" } else { "agents" },
            "search": setting_title(opened),
            "setting": opened,
        },
    }));
    rows
}

/// The status row of a compaction with a reason, or `None` when it has none.
///
/// `statuses` is the row in the shape every status row has; `compaction` holds what only this one
/// has: `note` (the line under it), `menu` and `undo` (the command of an Undo button, after it was
/// turned off from this row).
pub fn presentation(message: &ChatMessage, tokens: Option<String>) -> Option<Value> {
    let info = message.compaction.as_ref()?;
    let reason = info.reason.as_deref()?;
    let setting = info.setting.as_deref().unwrap_or_default();
    let (label, why) = words(reason, setting, info.agent.as_deref());
    let switch = info.switch.as_ref();
    let (note, failed) = match switch {
        Some(switch) if switch.failed.is_some() => {
            (switch.failed.clone().unwrap_or_default(), true)
        }
        Some(switch) if switch.changed => (changed_words(setting, switch), false),
        Some(switch) if !switch.on && !why.is_empty() => {
            (format!("{why} This is turned off now."), false)
        }
        _ => (why, false),
    };
    let undo = switch
        .filter(|switch| switch.changed && !switch.on && switch.failed.is_none())
        .map(|_| switch_command(&message.id, setting, true));
    Some(json!({
        "kind": "status",
        "subject": "compaction",
        "label": label,
        "text": "",
        "statuses": [{ "label": label, "tone": "neutral", "detail": tokens }],
        "compaction": {
            "note": note,
            "failed": failed,
            "menu": menu(&message.id, reason, setting, switch),
            "undo": undo,
        },
    }))
}

/// A change made from a row's menu, until the chat is left.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CompactionChange {
    /// The row it was made from, which says so.
    pub row: String,
    pub setting: String,
    /// gxserver said this chat's own agent keeps the old choice until it is started again.
    pub later: bool,
    pub failed: Option<String>,
    /// The call still out.
    pub request: Option<u64>,
}

/// Where the settings stand and what was changed here: what the rows' switches are drawn from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CompactionSwitches {
    /// Each setting of [`SWITCHES`] on the chat's computer; empty from an older gxserver.
    pub on: BTreeMap<String, bool>,
    pub change: Option<CompactionChange>,
    /// The chat's agent as its rows name it; only on the copy [`for_rows`] makes.
    pub agent: Option<String>,
}

/// What the rows are drawn from: the switches, and who the chat's agent is.
pub fn for_rows(state: &ChatState) -> CompactionSwitches {
    CompactionSwitches {
        agent: crate::announcements::known_agent_name(state),
        ..state.core.compaction.clone()
    }
}

/// Puts each row's switch on it, as `switches` has it now, and the agent's name on the ones the
/// agent did by itself.
pub fn stamp_switches(rows: &mut [ChatRow], switches: &CompactionSwitches) {
    for row in rows {
        if reason_of(row) == Some("full")
            && row
                .compaction
                .as_ref()
                .is_some_and(|info| info.agent != switches.agent)
        {
            if let Some(info) = &mut Arc::make_mut(row).compaction {
                info.agent = switches.agent.clone();
            }
        }
        let Some(setting) = row
            .compaction
            .as_ref()
            .and_then(|info| info.setting.as_deref())
        else {
            continue;
        };
        let change = switches
            .change
            .as_ref()
            .filter(|change| change.row == row.id && change.setting == setting);
        let switch = switches.on.get(setting).map(|on| CompactionSwitch {
            on: *on,
            changed: change.is_some(),
            later: change.is_some_and(|change| change.later),
            failed: change.and_then(|change| change.failed.clone()),
        });
        if row.compaction.as_ref().map(|info| &info.switch) != Some(&switch) {
            if let Some(info) = &mut Arc::make_mut(row).compaction {
                info.switch = switch;
            }
        }
    }
}

/// `setAutomaticCompaction`: changes the setting on the computer the chat runs on. The row says so
/// at once; gxserver's answer says whether this chat keeps the old choice for now.
pub fn set(state: &mut ChatState, action: &UserAction) -> Vec<Effect> {
    let text = |key: &str| {
        action
            .param(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let (row, setting) = (text("id"), text("setting"));
    let on = action.param("on").and_then(Value::as_bool) == Some(true);
    let waiting = state
        .core
        .compaction
        .change
        .as_ref()
        .is_some_and(|change| change.request.is_some());
    if waiting || !SWITCHES.contains(&setting.as_str()) {
        return Vec::new();
    }
    let request_id = state.core.allocate_request_id();
    state.core.compaction.on.insert(setting.clone(), on);
    if setting == OFFER {
        state.core.offer_compact_before_sending = Some(on);
    }
    state.core.compaction.change = Some(CompactionChange {
        row,
        setting: setting.clone(),
        later: false,
        failed: None,
        request: Some(request_id),
    });
    state.core.request_publish();
    vec![Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::SetAutomaticCompaction,
        params: Box::new(json!({
            "projectId": state.identity.project_id,
            "sessionId": state.identity.session_id,
            "setting": setting,
            "on": on,
        })),
    }]
}

/// gxserver answered [`set`]. A refusal puts the switch back and says why on the row.
pub fn settled(state: &mut ChatState, request_id: u64, outcome: &RpcOutcome) {
    let Some(change) = state
        .core
        .compaction
        .change
        .as_mut()
        .filter(|change| change.request == Some(request_id))
    else {
        return;
    };
    change.request = None;
    match outcome {
        RpcOutcome::Ok { result } => {
            change.later = result.get("appliesHere").and_then(Value::as_bool) == Some(false);
        }
        RpcOutcome::Err { message, .. } => {
            let why = message.trim();
            change.failed = Some(if why.is_empty() {
                "That didn't change. Try again, or change it in Settings.".to_string()
            } else {
                format!("That didn't change. {why}")
            });
            let setting = change.setting.clone();
            if let Some(on) = state.core.compaction.on.get_mut(&setting) {
                *on = !*on;
                if setting == OFFER {
                    state.core.offer_compact_before_sending = Some(*on);
                }
            }
        }
    }
    state.core.request_publish();
}

/// A read said where the settings stand. A change still on its way keeps what the user picked.
pub fn apply_read(state: &mut ChatState, on: &BTreeMap<String, bool>) {
    let waiting = state
        .core
        .compaction
        .change
        .as_ref()
        .is_some_and(|change| change.request.is_some());
    if waiting || state.core.compaction.on == *on {
        return;
    }
    // Changed somewhere else since: the row's own "Turned off" would no longer be true.
    if let Some(change) = &state.core.compaction.change {
        if state.core.compaction.on.get(&change.setting) != on.get(&change.setting) {
            state.core.compaction.change = None;
        }
    }
    state.core.compaction.on = on.clone();
    state.core.request_publish();
}
