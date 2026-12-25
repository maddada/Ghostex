//! A started chat goes to another project or computer, as the same chat: the where pill's project
//! and computer lists, the questions before it goes and what the chat says when it could not.
//!
//! CDXC:SessionChat 2026-12-23 DECISION:
//! User: "even handing over between machines should stay in the same chat!!", "to actually switch
//! between machines or switch agents it's all done from the machine picker pill". A pick in the
//! pill's lists moves the chat at once when its agent is idle, and asks first only while the agent
//! is working (Q2392) or when the branch there is another one (the notice of 2026-10-25, Q545,
//! kept: the code stays where it is). Supersedes "no Move to another computer" in the pill's
//! details (2026-11-17, Q3784).
//!
//! The core words and asks; the host moves, because only it is connected to both computers. The
//! host action is `moveChat {machineId, projectId, project, computer, fromComputer, stopWorking,
//! branchesSeen}`, and the host answers with `{type: "wherePill", do: "moveStopped", code,
//! message}` when the chat did not go. One that went is another session the host opens.
//! SEE-ALSO: server/src/joined_chat/computer.rs and server/src/no_project/move_chat.rs (the
//! moves), apps/desktop/src/app/gx_store/chat_move.rs and
//! apps/mobile/app/src/chat/native/chatMove.ts (the hosts).

use serde_json::{json, Value};

use crate::action::UserAction;
use crate::effect::Effect;
use crate::state::ChatState;

pub const WORKING_CARD: &str = "chatMoveWorking";
pub const BRANCH_CARD: &str = "chatMoveBranch";
pub const MOVING_CARD: &str = "chatMoving";
pub const FAILED_CARD: &str = "chatMoveFailed";

/// gxserver's refusal while the agent works, and the host's when the branches differ.
const AGENT_WORKING: &str = "agentWorking";
const BRANCHES_DIFFER: &str = "branchesDiffer";

/// gxserver's sentence for that refusal while a turn runs. When only a background job is left, its
/// sentence names the job instead.
pub const STILL_WORKING: &str = "The agent is still working.";

/// What the question before such a move says, from gxserver's sentence.
pub fn working_words(message: &str) -> String {
    const STOPS: &str = "Moving stops it. Anything it was in the middle of stays unfinished.";
    match message.trim() {
        "" | STILL_WORKING => STOPS.to_string(),
        jobs => format!("{jobs} {STOPS}"),
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatMoveState {
    pub target: Target,
    pub step: Step,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Step {
    #[default]
    Idle,
    /// Waits for "Stop and move".
    Working,
    /// Waits for "Move anyway".
    Branches,
    Moving,
    Failed,
}

/// Where the chat goes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Target {
    pub machine_id: String,
    pub project_id: String,
    pub project: String,
    pub computer: String,
    pub from_computer: String,
    /// On the computer the chat is on already, so only its project changes.
    pub same_computer: bool,
    stop_working: bool,
    branches_seen: bool,
    /// What the last answer said.
    message: String,
}

impl Target {
    fn place(&self) -> &str {
        if self.same_computer {
            &self.project
        } else {
            &self.computer
        }
    }
}

/// Whether the pill's lists move this chat: the chats whose agent can change in place
/// (`chatAgents`), without the ones that stay where they are (`chatStays`: a coordinator and its
/// threads, a GBot's chat, Ghostex AI). Chats in a box and older computers have neither.
pub fn offered(state: &ChatState) -> bool {
    crate::menus::chat_switch::in_place(state)
        && !state.session.chat_stays
        && state.extras.chat_move.step != Step::Moving
}

fn text(action: &UserAction, key: &str) -> String {
    action
        .param(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string()
}

/// `{type: "wherePill", do: "move" | "moveStopped", ...}`.
pub fn handle(state: &mut ChatState, action: &UserAction) -> Vec<Effect> {
    if text(action, "do") == "moveStopped" {
        return stopped(state, &text(action, "code"), text(action, "message"));
    }
    let target = Target {
        machine_id: text(action, "machineId"),
        project_id: text(action, "projectId"),
        project: text(action, "project"),
        computer: text(action, "computer"),
        from_computer: text(action, "fromComputer"),
        same_computer: action.param("sameComputer").and_then(Value::as_bool) == Some(true),
        ..Target::default()
    };
    if target.machine_id.is_empty() || target.project_id.is_empty() || !offered(state) {
        return Vec::new();
    }
    state.extras.chat_move.target = target;
    go(state)
}

fn go(state: &mut ChatState) -> Vec<Effect> {
    let working = crate::session::working::is_working(state);
    let waited = crate::composer::unsend::send_before_change(state);
    let chat_move = &mut state.extras.chat_move;
    state.core.request_publish();
    if waited || working && !chat_move.target.stop_working {
        chat_move.step = Step::Working;
        chat_move.target.message.clear();
        return Vec::new();
    }
    chat_move.step = Step::Moving;
    let target = &chat_move.target;
    vec![Effect::HostAction {
        action: "moveChat".to_string(),
        params: Box::new(json!({
            "machineId": target.machine_id,
            "projectId": target.project_id,
            "project": target.project,
            "computer": target.computer,
            "fromComputer": target.from_computer,
            "sameComputer": target.same_computer,
            "stopWorking": target.stop_working,
            "branchesSeen": target.branches_seen,
        })),
    }]
}

/// The chat did not go, and is as it was.
fn stopped(state: &mut ChatState, code: &str, message: String) -> Vec<Effect> {
    let chat_move = &mut state.extras.chat_move;
    if chat_move.step != Step::Moving {
        return Vec::new();
    }
    chat_move.target.message = message;
    chat_move.step = match code {
        AGENT_WORKING => Step::Working,
        BRANCHES_DIFFER => Step::Branches,
        _ => Step::Failed,
    };
    state.core.request_publish();
    Vec::new()
}

fn command(card: &str, step: &str) -> Value {
    json!({ "type": "composerCard", "card": card, "do": step })
}

/// The card, for `composerCards`.
pub fn cards(state: &ChatState) -> Vec<Value> {
    let ChatMoveState { target, step } = &state.extras.chat_move;
    let ask = |card: &str, title: String, body: String, go: &str| {
        json!({
            "id": card,
            "tone": "wait",
            "title": title,
            "body": body,
            "error": "",
            "busy": false,
            "actions": [
                { "id": "cancel", "label": "Cancel", "command": command(card, "close") },
                { "id": "move", "label": go, "primary": true, "command": command(card, "move") },
            ],
        })
    };
    let place = target.place();
    match step {
        Step::Idle => Vec::new(),
        Step::Working => vec![ask(
            WORKING_CARD,
            format!(
                "{} is still working",
                crate::menus::chat_switch::current_name(state)
            ),
            working_words(&target.message),
            "Stop and move",
        )],
        Step::Branches => vec![ask(
            BRANCH_CARD,
            "The branches are different".to_string(),
            format!(
                "{} The chat moves, and your code stays where it is.",
                target.message
            )
            .trim()
            .to_string(),
            "Move anyway",
        )],
        Step::Moving => vec![json!({
            "id": MOVING_CARD,
            "tone": "wait",
            "title": format!("Moving to {place}"),
            "body": "This chat opens there when it is ready.",
            "error": "",
            "busy": true,
            "actions": [],
        })],
        Step::Failed => vec![json!({
            "id": FAILED_CARD,
            "tone": "warning",
            "title": format!("Not moved to {place}"),
            "body": if target.message.is_empty() {
                "This chat is as it was, and nothing was lost.".to_string()
            } else {
                format!("{} This chat is as it was.", target.message)
            },
            "error": "",
            "busy": false,
            "close": { "label": "Close", "command": command(FAILED_CARD, "close") },
            "actions": [],
        })],
    }
}

pub fn is_card(card: &str) -> bool {
    matches!(card, WORKING_CARD | BRANCH_CARD | MOVING_CARD | FAILED_CARD)
}

/// A button of one of these cards.
pub fn card_action(state: &mut ChatState, card: &str, step: &str) -> Vec<Effect> {
    if step == "move" {
        let chat_move = &mut state.extras.chat_move;
        match (card, chat_move.step) {
            (WORKING_CARD, Step::Working) => chat_move.target.stop_working = true,
            (BRANCH_CARD, Step::Branches) => chat_move.target.branches_seen = true,
            _ => return Vec::new(),
        }
        return go(state);
    }
    state.extras.chat_move = ChatMoveState::default();
    state.core.request_publish();
    Vec::new()
}
