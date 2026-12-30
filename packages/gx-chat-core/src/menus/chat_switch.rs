//! Another agent takes over a chat that already has a conversation, in the same chat
//! (gxserver's `/api/switchChatAgent`, server/src/joined_chat/switch.rs): the model picker's other
//! agents, the question while the agent works, and the card when the new agent could not start.
//!
//! CDXC:SessionChat 2026-12-23 DECISION:
//! User: "i want switching between agents or handing over to be in the same chat", "to actually
//! switch between machines or switch agents it's all done from the machine picker pill or the model
//! picker ui", and (Q2392) "when working": picking another agent's model switches an idle chat with
//! that one click, and asks first ("Stop and switch" or Cancel) only while the agent is working.
//! Supersedes the Handoff dialog a pick opened (2026-09-21) and the handoff mark on other agents'
//! tabs (2026-09-24). Since 2026-12-24 coordinators and their threads, GBots' chats and Ghostex AI
//! change their agent this way too (user: "implement this too please", server/src/joined_chat/role.rs).
//! A chat that keeps its agent (`chatAgents` empty: a chat in a box that shows no messages here)
//! lists its own agent's models.
//!
//! CDXC:SessionChat 2026-12-24 WHY:
//! A computer on 14.1.0 or older sends no `chatAgents` at all. The phone's over-the-air updates
//! reach people before their computers update, and without its Handoff sheet picking another
//! agent's model there did nothing. So for a host that still has the sheet
//! (`StartConfig::handoff_sheet`) such a pick is the `handoffToModel` host action again. The
//! desktop has no such sheet and lists the chat's own agent there.
//! SEE-ALSO: extras/composer_cards.rs (draws the cards' document), menus/actions.rs (the switch
//! itself, shared with a new chat's).

use serde_json::{json, Value};

use crate::effect::Effect;
use crate::menus::option_menus::DraftAgent;
use crate::state::{ChatState, DraftAgentSwitch, DraftHandoffModel};

pub const WORKING_CARD: &str = "chatSwitchWorking";
pub const RUNNING_CARD: &str = "chatSwitchRunning";
pub const FAILED_CARD: &str = "chatSwitchFailed";

/// gxserver's refusals (`joined_chat/switch.rs`).
const AGENT_WORKING: &str = "agentWorking";
const AGENT_NOT_SIGNED_IN: &str = "agentNotSignedIn";
const AGENT_NOT_STARTED: &str = "agentNotStarted";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatSwitchState {
    /// The pick that waits for "Stop and switch".
    pub asked: Option<Pick>,
    pub failed: Option<Failed>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pick {
    pub switch: DraftAgentSwitch,
    /// The model the new agent takes only once it runs (`DraftHandoffModel`).
    pub later_model: Option<DraftHandoffModel>,
}

/// The switch that did not happen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Failed {
    pub agent_id: String,
    pub signed_out: bool,
    /// gxserver's sentence.
    pub message: String,
    pub could_not_start: bool,
}

/// The agents this chat can go on with: a new chat's list, or a started chat's when gxserver
/// switches it in place.
pub fn agents(state: &ChatState) -> Option<&Value> {
    state
        .session
        .available_agents
        .as_ref()
        .or(chat_agents(state))
}

/// A started chat's agents, when it has any to go on with.
fn chat_agents(state: &ChatState) -> Option<&Value> {
    state
        .session
        .chat_agents
        .as_ref()
        .filter(|agents| agents.as_array().is_some_and(|agents| !agents.is_empty()))
}

/// A started chat on a computer that can't switch it in place, on a host with the Handoff sheet:
/// another agent's model opens that sheet. Only once a read has answered, so a chat that is still
/// loading never looks like an older computer's.
pub fn hands_off(state: &ChatState) -> bool {
    state.session.agent_fields_known
        && state.session.available_agents.is_none()
        && state.session.chat_agents.is_none()
        && state
            .session
            .boot_config
            .as_ref()
            .is_some_and(|config| config.handoff_sheet)
}

/// A started chat that switches in place.
pub fn in_place(state: &ChatState) -> bool {
    state.session.available_agents.is_none() && chat_agents(state).is_some()
}

fn agent(state: &ChatState, agent_id: &str) -> Option<DraftAgent> {
    DraftAgent::list(agents(state))?
        .into_iter()
        .find(|agent| agent.agent_id == agent_id)
}

fn agent_name(state: &ChatState, agent_id: Option<&str>) -> String {
    agent_id
        .and_then(|id| agent(state, id))
        .map(|agent| agent.name)
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "The agent".to_string())
}

/// The name of the agent that has the chat.
pub fn current_name(state: &ChatState) -> String {
    agent_name(state, state.session.session_agent_id.as_deref())
}

/// A pick while the agent works becomes the question instead of the switch.
pub fn ask(state: &mut ChatState, switch: &DraftAgentSwitch) -> bool {
    if !in_place(state) || switch.stop_working {
        return false;
    }
    let working = crate::session::working::is_working(state);
    if !crate::composer::unsend::send_before_change(state) && !working {
        return false;
    }
    state.menus.chat_switch = ChatSwitchState {
        asked: Some(Pick {
            switch: switch.clone(),
            later_model: None,
        }),
        failed: None,
    };
    state.core.request_publish();
    true
}

/// Keeps the model the new agent takes once it runs with the pick that waits for an answer.
pub fn keep_model(state: &mut ChatState, model: DraftHandoffModel) {
    if let Some(asked) = state.menus.chat_switch.asked.as_mut() {
        asked.later_model = Some(model);
    }
}

/// gxserver refused the switch: the chat is as it was. An agent that started working in between
/// turns the pick into the question; everything else says what happened.
pub fn refused(
    state: &mut ChatState,
    switch: DraftAgentSwitch,
    later_model: Option<DraftHandoffModel>,
    code: Option<&str>,
    message: &str,
) {
    state.menus.chat_switch = if code == Some(AGENT_WORKING) {
        ChatSwitchState {
            asked: Some(Pick {
                switch: DraftAgentSwitch {
                    request_id: None,
                    ..switch
                },
                later_model,
            }),
            failed: None,
        }
    } else {
        ChatSwitchState {
            asked: None,
            failed: Some(Failed {
                agent_id: switch.agent_id,
                signed_out: code == Some(AGENT_NOT_SIGNED_IN),
                could_not_start: matches!(code, Some(AGENT_NOT_SIGNED_IN | AGENT_NOT_STARTED)),
                message: message.trim().to_string(),
            }),
        }
    };
    // The card says it; the chat box's own error line would say it twice.
    state.core.claim_refusal();
    state.core.request_publish();
}

fn command(card: &str, step: &str) -> Value {
    json!({ "type": "composerCard", "card": card, "do": step })
}

/// The cards, for `composerCards`.
pub fn cards(state: &ChatState) -> Vec<Value> {
    let switch = &state.menus.chat_switch;
    let mut out = Vec::new();
    // Starting the other agent takes some seconds; a new chat's switch has its own look.
    let running = state.menus.draft_agent_switch.as_ref();
    if let Some(running) = running.filter(|_| in_place(state)) {
        let name = agent_name(state, Some(&running.agent_id));
        out.push(json!({
            "id": RUNNING_CARD,
            "tone": "wait",
            "title": format!("Switching to {name}"),
            "body": format!("Your next message goes to {name}."),
            "error": "",
            "busy": true,
            "actions": [],
        }));
    }
    if switch.asked.is_some() {
        out.push(json!({
            "id": WORKING_CARD,
            "tone": "wait",
            "title": format!(
                "{} is still working",
                current_name(state)
            ),
            "body": "Switching stops it. Anything it was in the middle of stays unfinished.",
            "error": "",
            "busy": false,
            "actions": [
                { "id": "cancel", "label": "Cancel", "command": command(WORKING_CARD, "cancel") },
                { "id": "switch", "label": "Stop and switch", "primary": true, "command": command(WORKING_CARD, "switch") },
            ],
        }));
    }
    if let Some(failed) = &switch.failed {
        let name = agent_name(state, Some(&failed.agent_id));
        let family = agent(state, &failed.agent_id)
            .and_then(|agent| agent.base_agent_id.or(agent.icon))
            .unwrap_or_else(|| failed.agent_id.clone());
        let mut actions = Vec::new();
        if failed.signed_out {
            // Settings > Accounts signs in to the agents it manages; the others sign in from their
            // own row in Settings > Agents.
            let several_grok = || {
                crate::menus::options::accounts_state(state).is_some_and(|accounts| {
                    let mut accounts = accounts.accounts.iter();
                    accounts.any(|account| account.provider.as_deref() == Some("grok"))
                })
            };
            let open = if matches!(family.as_str(), "claude" | "codex")
                || (matches!(family.as_str(), "grok" | "grok-build") && several_grok())
            {
                "openAccountsSettings"
            } else {
                "openAgentSettings"
            };
            actions.push(json!({
                "id": "signIn",
                "label": format!("Sign in to {name}"),
                "primary": true,
                // Signed in where this chat runs, whichever computer that is.
                "command": { "type": open, "there": true },
            }));
        }
        out.push(json!({
            "id": FAILED_CARD,
            "tone": "warning",
            "title": if failed.could_not_start {
                format!("{name} could not start")
            } else {
                format!("Not switched to {name}")
            },
            "body": if failed.message.is_empty() {
                "This chat is as it was, and nothing was lost.".to_string()
            } else {
                failed.message.clone()
            },
            "error": "",
            "busy": false,
            "close": { "label": "Close", "command": command(FAILED_CARD, "close") },
            "actions": actions,
        }));
    }
    out
}

pub fn is_card(card: &str) -> bool {
    matches!(card, WORKING_CARD | FAILED_CARD)
}

/// A button of one of these cards.
pub fn card_action(state: &mut ChatState, card: &str, step: &str) -> Vec<Effect> {
    if (card, step) == (WORKING_CARD, "switch") {
        let Some(pick) = state.menus.chat_switch.asked.take() else {
            return Vec::new();
        };
        let effects = crate::menus::actions::begin_switch(
            state,
            DraftAgentSwitch {
                stop_working: true,
                request_id: None,
                ..pick.switch
            },
        );
        state.pickers.draft_handoff_model = pick.later_model;
        return effects;
    }
    state.menus.chat_switch = ChatSwitchState::default();
    state.core.request_publish();
    Vec::new()
}

/// The question goes once the chat has another agent, or can't change it any more.
pub fn settle(state: &mut ChatState) {
    let gone = state.menus.chat_switch.asked.as_ref().is_some_and(|pick| {
        !in_place(state)
            || state.session.session_agent_id.as_deref() == Some(pick.switch.agent_id.as_str())
    });
    if gone {
        state.menus.chat_switch.asked = None;
        state.core.request_publish();
    }
}
